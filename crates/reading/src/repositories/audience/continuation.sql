-- The 4,097th row is an overflow sentinel, never a partial denominator.
WITH anchor AS MATERIALIZED (
    SELECT (transaction_timestamp() AT TIME ZONE 'UTC')::date AS today
), bounds AS MATERIALIZED (
    SELECT today-7 AS mature_until_day,
           (today::timestamp AT TIME ZONE 'UTC') AS hi,
           ((today-7)::timestamp AT TIME ZONE 'UTC') AS cut,
           ((today-7-2*$1::integer)::timestamp AT TIME ZONE 'UTC') AS lo
    FROM anchor
), periods AS MATERIALIZED (
    SELECT v.ordinal,b.cut-(v.ordinal+1)*$1::integer*interval '24 hours' AS lo,
           b.cut-v.ordinal*$1::integer*interval '24 hours' AS hi
    FROM bounds b CROSS JOIN (VALUES (0),(1)) v(ordinal)
), eligible AS MATERIALIZED (
    SELECT EXISTS(SELECT 1 FROM reader_return_public_books WHERE id=$2) AS allowed
), completions AS MATERIALIZED (
    SELECT c.* FROM reader_chapter_completions c CROSS JOIN bounds b CROSS JOIN eligible e
    WHERE e.allowed AND c.book_id=$2 AND c.completed_at>=b.lo AND c.completed_at<b.cut
    ORDER BY c.completed_at LIMIT 4097
), starts AS MATERIALIZED (
    SELECT c.* FROM reader_chapter_starts c CROSS JOIN bounds b CROSS JOIN eligible e
    WHERE e.allowed AND c.book_id=$2 AND c.started_at>=b.lo AND c.started_at<b.hi
    ORDER BY c.started_at LIMIT 4097
), verified_completions AS MATERIALIZED (
    SELECT c.user_id,c.chapter_id,c.completed_at,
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
    FROM completions c LEFT JOIN outbox_events e ON e.id=c.source_event_id
), verified_starts AS MATERIALIZED (
    SELECT c.user_id,c.chapter_id,c.started_at,
        COALESCE(e.event_type='ChapterStartedV1' AND e.schema_version=1
           AND e.aggregate_kind='chapter' AND e.aggregate_id=c.chapter_id
           AND e.payload->>'user_id'=c.user_id::text
           AND e.payload->>'book_id'=c.book_id::text
           AND e.payload->>'chapter_id'=c.chapter_id::text
           AND e.payload->>'version_id'=c.first_version_id::text
           AND ((c.purchase_id IS NULL AND e.payload->>'authority'='C-verified-free-start'
                 AND NOT(e.payload ? 'purchase_id'))
             OR (c.purchase_id IS NOT NULL AND e.payload->>'authority'='C-verified-purchased-start'
                 AND e.payload->>'purchase_id'=c.purchase_id::text)),false) AS verified
    FROM starts c LEFT JOIN outbox_events e ON e.id=c.source_event_id
), gate AS MATERIALIZED (
    SELECT e.allowed
        AND (SELECT count(*) FROM completions)<=4096
        AND (SELECT count(*) FROM starts)<=4096
        AND NOT EXISTS(SELECT 1 FROM verified_completions WHERE NOT verified)
        AND NOT EXISTS(SELECT 1 FROM verified_starts WHERE NOT verified) AS available
    FROM eligible e
), firsts AS MATERIALIZED (
    SELECT DISTINCT ON (p.ordinal,c.user_id) p.ordinal,c.user_id,c.chapter_id,c.completed_at
    FROM verified_completions c JOIN periods p ON c.completed_at>=p.lo AND c.completed_at<p.hi
    CROSS JOIN gate g WHERE g.available AND c.verified
    ORDER BY p.ordinal,c.user_id,c.completed_at,c.chapter_id
), reached AS MATERIALIZED (
    SELECT DISTINCT f.ordinal,f.user_id
    FROM firsts f JOIN verified_starts s ON s.user_id=f.user_id
        AND s.chapter_id<>f.chapter_id
        AND s.started_at>f.completed_at
        AND s.started_at<=f.completed_at+interval '168 hours'
    WHERE s.verified
)
SELECT p.ordinal,b.mature_until_day::text AS mature_until_day,g.available,
       count(f.user_id) AS enrolled,count(r.user_id) AS continued
FROM periods p CROSS JOIN bounds b CROSS JOIN gate g
LEFT JOIN firsts f ON f.ordinal=p.ordinal
LEFT JOIN reached r ON r.ordinal=f.ordinal AND r.user_id=f.user_id
GROUP BY p.ordinal,b.mature_until_day,g.available ORDER BY p.ordinal
