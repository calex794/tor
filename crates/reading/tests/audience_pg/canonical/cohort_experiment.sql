-- Test-only, single-book prototype. UTC dates, fixed exclusive cutoff.
-- Same completion/outbox authority predicate as C's canonical/common.sql.
-- No persistence, subject, receipt, consent or individual output.
WITH limits AS (
    SELECT $2::text::date AS cohort_from,$3::text::date AS cutoff
), eligible AS (
    SELECT id FROM reader_return_public_books WHERE id=$1
), facts AS MATERIALIZED (
    SELECT c.user_id,(c.completed_at AT TIME ZONE 'UTC')::date AS day,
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
    FROM reader_chapter_completions c JOIN eligible b ON b.id=c.book_id
    LEFT JOIN outbox_events e ON e.id=c.source_event_id CROSS JOIN limits l
    WHERE c.completed_at < (l.cutoff::timestamp AT TIME ZONE 'UTC')
), firsts AS (
    SELECT user_id,min(day) AS day FROM facts WHERE verified GROUP BY user_id
), cohorts AS (
    SELECT f.* FROM firsts f CROSS JOIN limits l WHERE f.day>=l.cohort_from
), days AS (
    SELECT DISTINCT user_id,day FROM facts WHERE verified
), horizons(horizon) AS (
    VALUES (1),(7),(30)
), quality AS (
    SELECT count(*) FILTER(WHERE NOT verified) AS unmatched FROM facts
)
SELECT h.horizon,
    count(f.user_id) FILTER(WHERE f.day+h.horizon<l.cutoff) AS mature,
    count(f.user_id) FILTER(WHERE f.day+h.horizon<l.cutoff AND d.user_id IS NOT NULL) AS returned,
    q.unmatched
FROM eligible b CROSS JOIN limits l CROSS JOIN horizons h CROSS JOIN quality q
LEFT JOIN cohorts f ON true
LEFT JOIN days d ON d.user_id=f.user_id AND d.day=f.day+h.horizon
GROUP BY h.horizon,q.unmatched ORDER BY h.horizon
