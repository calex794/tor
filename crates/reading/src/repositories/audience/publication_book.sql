WITH anchor AS MATERIALIZED (
    SELECT (transaction_timestamp() AT TIME ZONE 'UTC')::date AS today
), periods AS MATERIALIZED (
    SELECT v.ordinal,a.today,
        (a.today-(v.ordinal+1)*$1::integer)::timestamp AT TIME ZONE 'UTC' AS lo,
        (a.today-v.ordinal*$1::integer)::timestamp AT TIME ZONE 'UTC' AS hi
    FROM anchor a CROSS JOIN (VALUES (0),(1)) v(ordinal)
)
SELECT p.ordinal,p.today::text AS until_day,
    CASE WHEN r.n<=4096 THEN r.n END AS releases,
    CASE WHEN q.n<=4096 THEN q.n END AS requests,
    transaction_timestamp()::text AS oldest_snapshot,
    transaction_timestamp()::text AS newest_snapshot
FROM periods p
CROSS JOIN LATERAL (
    SELECT count(*) AS n FROM (
        SELECT 1 FROM public.home_release_facts r
        WHERE r.book_id=$2 AND r.released_at>=p.lo AND r.released_at<p.hi
        ORDER BY r.released_at DESC LIMIT 4097
    ) picked
) r
CROSS JOIN LATERAL (
    SELECT count(*) AS n FROM (
        SELECT 1 FROM public.reader_continuation_demand q
        WHERE q.book_id=$2 AND q.created_at>=p.lo AND q.created_at<p.hi
        ORDER BY q.created_at DESC LIMIT 4097
    ) picked
) q ORDER BY p.ordinal
