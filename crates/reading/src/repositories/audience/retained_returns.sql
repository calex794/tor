WITH anchor AS MATERIALIZED (
    SELECT (transaction_timestamp() AT TIME ZONE 'UTC')::date AS today
), requested AS MATERIALIZED (
    SELECT unnest($2::bigint[]) AS book_id
), eligible AS MATERIALIZED (
    SELECT b.id AS book_id FROM reader_return_public_books b JOIN requested r ON r.book_id=b.id
), windows AS MATERIALIZED (
    SELECT h.horizon,a.today-h.horizon-$1::integer AS from_day,
        a.today-h.horizon AS until_day,a.today
    FROM anchor a CROSS JOIN (VALUES (7),(30)) AS h(horizon)
), bounds AS (
    SELECT min(from_day)::timestamp AT TIME ZONE 'UTC' AS from_at,
        max(until_day)::timestamp AT TIME ZONE 'UTC' AS until_at,
        max(today)::timestamp AT TIME ZONE 'UTC' AS today_at FROM windows
), candidates AS MATERIALIZED (
    -- Find possible entrants, including rows with incomplete proofs.
    SELECT DISTINCT c.user_id,c.book_id FROM reader_chapter_completions c
    JOIN eligible b ON b.book_id=c.book_id CROSS JOIN bounds a
    WHERE c.completed_at>=a.from_at AND c.completed_at<a.until_at
), facts AS MATERIALIZED (
    -- Inspect the retained history of those pairs, not just the cohort window.
    SELECT c.user_id,c.book_id,(c.completed_at AT TIME ZONE 'UTC')::date AS day,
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
    JOIN candidates p ON p.user_id=c.user_id AND p.book_id=c.book_id
    LEFT JOIN outbox_events e ON e.id=c.source_event_id
    CROSS JOIN bounds a WHERE c.completed_at<a.today_at
), days AS MATERIALIZED (
    SELECT user_id,book_id,day,bool_or(verified) AS verified,
        bool_or(NOT verified) AS unmatched FROM facts GROUP BY 1,2,3
), pairs AS MATERIALIZED (
    SELECT user_id,book_id,min(day) FILTER(WHERE verified) AS first_day,
        bool_or(unmatched) AS incomplete FROM days GROUP BY 1,2
), incomplete AS (
    SELECT book_id,bool_or(incomplete) AS incomplete FROM pairs GROUP BY book_id
), grouped AS (
    SELECT p.book_id,w.horizon,count(*) AS enrolled,
        count(*) FILTER(WHERE d.verified) AS returned
    FROM pairs p JOIN windows w ON p.first_day>=w.from_day AND p.first_day<w.until_day
    LEFT JOIN days d ON d.user_id=p.user_id AND d.book_id=p.book_id
        AND d.day=p.first_day+w.horizon
    GROUP BY p.book_id,w.horizon
)
SELECT r.book_id,w.horizon,w.from_day::text AS from_day,w.until_day::text AS until_day,
    w.today::text AS closed_before_day,
    b.book_id IS NOT NULL AS eligible,
    COALESCE(i.incomplete,false) AS incomplete,
    COALESCE(g.enrolled,0)::bigint AS enrolled,COALESCE(g.returned,0)::bigint AS returned
FROM requested r CROSS JOIN windows w LEFT JOIN eligible b ON b.book_id=r.book_id
LEFT JOIN incomplete i ON i.book_id=r.book_id
LEFT JOIN grouped g ON g.book_id=r.book_id AND g.horizon=w.horizon
ORDER BY r.book_id,w.horizon
