-- Metadata only. A matching receipt does NOT prove current S3 bytes exist.
WITH release_candidates AS MATERIALIZED (
    SELECT chapter_id,version_id,storage_object_id
    FROM public.chapter_encrypted_release_events
    ORDER BY chapter_id DESC,version_id DESC LIMIT 513
), releases AS (
    SELECT * FROM release_candidates LIMIT 512
), checked AS (
    SELECT r.chapter_id,r.version_id,
           v.id IS NULL OR v.storage_object_id IS DISTINCT FROM r.storage_object_id
           OR o.state IS DISTINCT FROM 'attached' OR o.object_kind IS DISTINCT FROM 'chapter'
           OR o.codec IS DISTINCT FROM 'gzip' OR o.verified_at IS NULL OR o.attached_at IS NULL
           OR (v.body_markdown IS NULL AND
               o.plaintext_sha256 IS DISTINCT FROM v.content_sha256) AS bad
    FROM releases r LEFT JOIN public.chapter_versions v
      ON (v.chapter_id,v.id)=(r.chapter_id,r.version_id)
    LEFT JOIN public.storage_objects o ON o.id=r.storage_object_id
), report(check_id,examined,findings,limited,state) AS (
    SELECT 'storage_encrypted_release_binding',count(*),count(*) FILTER (WHERE bad),
           (SELECT count(*)>512 FROM release_candidates),'observed' FROM checked
)
SELECT row_to_json(report) FROM report ORDER BY check_id;
