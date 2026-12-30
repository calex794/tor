WITH expired AS MATERIALIZED (
    SELECT ctid FROM public.flow_reading_duration
    WHERE grain=$1 AND hour_utc<$2
    ORDER BY hour_utc LIMIT 256 FOR UPDATE SKIP LOCKED
)
DELETE FROM public.flow_reading_duration d USING expired e WHERE d.ctid=e.ctid
