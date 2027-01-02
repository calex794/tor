-- DIRECT-01: read-only, bounded runtime storage baseline.
-- Run with psql -X -v ON_ERROR_STOP=1 -d tor -f this file.
-- These are registered logical editions, not live S3 inventory or read rates.
BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY;
SET LOCAL statement_timeout = '10s';
SET LOCAL lock_timeout = '1s';
SELECT now() AS measured_at, current_database() AS database_name;

-- Plaintext FREE placement: explicit active pointer supersedes retained SINGLE.
WITH selected AS (
    SELECT g.placement_kind AS placement, g.size_bytes
    FROM public.free_edition_active_storage a
    JOIN public.free_edition_storage_generations g
      USING (chapter_id, version_id, generation)
    UNION ALL
    SELECT 'single', f.size_bytes
    FROM public.free_chapter_storage_objects f
    WHERE NOT EXISTS (
        SELECT 1 FROM public.free_edition_active_storage a
        WHERE (a.chapter_id, a.version_id) = (f.chapter_id, f.version_id)
    )
)
SELECT placement, count(*) AS editions, sum(size_bytes) AS plaintext_bytes
FROM selected GROUP BY placement ORDER BY placement;

-- Released encrypted bodyless editions only; absent selection = generation 0 SINGLE.
SELECT c.access_level AS current_tariff,
       CASE WHEN s.pack_id IS NULL THEN 'single' ELSE 'pack' END AS placement,
       count(*) AS editions,
       sum(o.size_bytes) AS ciphertext_bytes
FROM public.chapter_encrypted_release_events r
JOIN public.chapter_versions v
  ON (v.chapter_id, v.id, v.storage_object_id) =
     (r.chapter_id, r.version_id, r.storage_object_id)
JOIN public.storage_objects o ON o.id = r.storage_object_id
JOIN public.chapters c ON c.id = r.chapter_id
LEFT JOIN public.encrypted_edition_placement_selection s
  ON (s.chapter_id, s.version_id, s.object_id) = (r.chapter_id, r.version_id, o.id)
WHERE v.body_markdown IS NULL AND o.state = 'attached' AND o.object_kind = 'chapter'
GROUP BY 1, 2 ORDER BY 1, 2;

-- Physical catalog rows include retained objects and candidates; do not sum
-- them with logical edition bytes or infer that they are safe to delete.
SELECT 'free_single_receipts' AS registry, count(*) AS objects, sum(size_bytes) AS bytes
FROM public.free_chapter_storage_objects
UNION ALL
SELECT 'free_pack_catalog', count(*), sum(pack_bytes) FROM public.free_storage_packs
UNION ALL
SELECT 'encrypted_registry', count(*), sum(size_bytes) FROM public.storage_objects
UNION ALL
SELECT 'encrypted_pack_catalog', count(*), sum(pack_bytes) FROM public.encrypted_storage_packs
ORDER BY 1;

-- DIRECT-05: conservative demand signal, not total traffic. C's first
-- confirmed signed-in chapter starts omit anonymous reads and repeat opens.
-- Zero observations means UNKNOWN, never proven cold. "noncurrent" includes
-- historical AND unreleased/withdrawn receipts; this is not an eligibility
-- or deletion list. Aggregate only; no reader IDs, object keys or book text.
WITH recent AS (
    SELECT chapter_id, first_version_id AS version_id, count(*) AS first_starts
    FROM public.reader_chapter_starts
    WHERE started_at >= transaction_timestamp() - interval '30 days'
    GROUP BY chapter_id, first_version_id
), placements AS (
    SELECT a.chapter_id, a.version_id, 'free_plaintext' AS representation,
           g.placement_kind AS placement, g.size_bytes
    FROM public.free_edition_active_storage a
    JOIN public.free_edition_storage_generations g
      USING (chapter_id, version_id, generation)
    UNION ALL
    SELECT f.chapter_id, f.version_id, 'free_plaintext', 'single', f.size_bytes
    FROM public.free_chapter_storage_objects f
    WHERE NOT EXISTS (
        SELECT 1 FROM public.free_edition_active_storage a
        WHERE (a.chapter_id, a.version_id) = (f.chapter_id, f.version_id)
    )
    UNION ALL
    SELECT r.chapter_id, r.version_id, 'encrypted',
           CASE WHEN s.pack_id IS NULL THEN 'single' ELSE 'pack' END, o.size_bytes
    FROM public.chapter_encrypted_release_events r
    JOIN public.chapter_versions v
      ON (v.chapter_id, v.id, v.storage_object_id) =
         (r.chapter_id, r.version_id, r.storage_object_id)
    JOIN public.storage_objects o ON o.id = r.storage_object_id
    LEFT JOIN public.encrypted_edition_placement_selection s
      ON (s.chapter_id, s.version_id, s.object_id) = (r.chapter_id, r.version_id, o.id)
    WHERE v.body_markdown IS NULL AND o.state = 'attached' AND o.object_kind = 'chapter'
)
SELECT e.representation, e.placement,
       CASE WHEN p.version_id IS NOT NULL THEN 'current' ELSE 'noncurrent' END AS edition,
       CASE WHEN d.first_starts > 0 THEN 'observed' ELSE 'unknown' END AS demand_30d,
       count(*) AS editions, sum(e.size_bytes) AS logical_bytes,
       coalesce(sum(d.first_starts), 0) AS confirmed_first_starts_30d
FROM placements e
LEFT JOIN public.chapter_publications p
  ON (p.chapter_id, p.version_id) = (e.chapter_id, e.version_id)
LEFT JOIN recent d
  ON (d.chapter_id, d.version_id) = (e.chapter_id, e.version_id)
GROUP BY 1, 2, 3, 4 ORDER BY 1, 2, 3, 4;

-- Live HTTP read ratios and CPU/traffic must come from interval telemetry,
-- not from counts of catalog rows. No S3 call, key, URL or chapter body here.
COMMIT;
