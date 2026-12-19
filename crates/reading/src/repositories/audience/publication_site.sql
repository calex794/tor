WITH anchor AS MATERIALIZED (
    SELECT (transaction_timestamp() AT TIME ZONE 'UTC')::date AS today
), periods AS MATERIALIZED (
    SELECT v.ordinal,a.today-(v.ordinal+1)*$1::integer AS lo,
           a.today-v.ordinal*$1::integer AS hi,a.today
    FROM anchor a CROSS JOIN (VALUES (0),(1)) v(ordinal)
), captured AS MATERIALIZED (
    SELECT d.* FROM public.flow_publication_daily d CROSS JOIN anchor a
    WHERE d.day>=a.today-2*$1::integer AND d.day<a.today
), stamps AS (
    SELECT min(measured_at)::text AS oldest_snapshot,max(measured_at)::text AS newest_snapshot
    FROM captured
)
SELECT p.ordinal,p.today::text AS until_day,
    CASE WHEN count(d.releases)=$1 THEN sum(d.releases)::bigint END AS releases,
    CASE WHEN count(d.requests)=$1 THEN sum(d.requests)::bigint END AS requests,
    s.oldest_snapshot,s.newest_snapshot
FROM periods p CROSS JOIN stamps s LEFT JOIN captured d ON d.day>=p.lo AND d.day<p.hi
GROUP BY p.ordinal,p.today,s.oldest_snapshot,s.newest_snapshot ORDER BY p.ordinal
