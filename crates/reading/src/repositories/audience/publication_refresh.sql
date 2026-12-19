WITH bounds AS MATERIALIZED (
    SELECT (transaction_timestamp() AT TIME ZONE 'UTC')::date-$1::integer AS day
), releases AS MATERIALIZED (
    SELECT count(*) AS n FROM (
        SELECT 1 FROM public.home_release_facts r CROSS JOIN bounds b
        WHERE r.released_at>=b.day::timestamp AT TIME ZONE 'UTC'
          AND r.released_at<(b.day+1)::timestamp AT TIME ZONE 'UTC'
        ORDER BY r.released_at DESC LIMIT 16385
    ) picked
), requests AS MATERIALIZED (
    SELECT count(*) AS n FROM (
        SELECT 1 FROM public.reader_continuation_demand r CROSS JOIN bounds b
        WHERE r.created_at>=b.day::timestamp AT TIME ZONE 'UTC'
          AND r.created_at<(b.day+1)::timestamp AT TIME ZONE 'UTC'
        ORDER BY r.created_at DESC LIMIT 16385
    ) picked
)
INSERT INTO public.flow_publication_daily AS d(day,releases,requests,measured_at)
SELECT b.day,CASE WHEN r.n<=16384 THEN r.n END,
    CASE WHEN q.n<=16384 THEN q.n END,transaction_timestamp()
FROM bounds b CROSS JOIN releases r CROSS JOIN requests q
ON CONFLICT(day) DO UPDATE SET releases=excluded.releases,requests=excluded.requests,
    measured_at=excluded.measured_at
WHERE d.measured_at<=excluded.measured_at
