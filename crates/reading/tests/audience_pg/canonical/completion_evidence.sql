-- Shared evidence for test-only, explicitly bounded synthetic book sets.
-- Same completion/outbox authority predicate as C's canonical/common.sql.
-- No persistence, subject, receipt, consent or individual output.
WITH limits AS (
    SELECT $2::text::date AS cohort_from,$3::text::date AS cutoff
), eligible AS (
    SELECT id FROM reader_return_public_books WHERE id=ANY($1::bigint[])
), facts AS MATERIALIZED (
    SELECT c.user_id,c.book_id,c.completed_at,(c.completed_at AT TIME ZONE 'UTC')::date AS day,
        COALESCE(e.event_type='ChapterCompletedV1' AND e.schema_version=1
          AND e.aggregate_kind='chapter' AND e.aggregate_id=c.chapter_id
          AND e.payload->>'user_id'=c.user_id::text
          AND e.payload->>'book_id'=c.book_id::text
          AND e.payload->>'chapter_id'=c.chapter_id::text
          AND e.payload->>'version_id'=c.first_version_id::text
          AND ((c.purchase_id IS NULL AND e.payload->>'authority'='C-verified-free-position'
                AND NOT(e.payload ? 'purchase_id'))
            OR (c.purchase_id IS NOT NULL AND e.payload->>'authority'='C-verified-purchased-position'
                AND e.payload->>'purchase_id'=c.purchase_id::text)),false) AS verified
    FROM reader_chapter_completions c
    LEFT JOIN outbox_events e ON e.id=c.source_event_id CROSS JOIN limits l
    WHERE c.book_id=ANY($1::bigint[])
      AND c.completed_at < (l.cutoff::timestamp AT TIME ZONE 'UTC')
),
