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

-- Live HTTP read ratios and CPU/traffic must come from interval telemetry,
-- not from counts of catalog rows. No S3 call, key, URL or chapter body here.
COMMIT;
