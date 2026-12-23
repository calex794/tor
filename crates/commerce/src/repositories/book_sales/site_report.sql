-- Exact at this read snapshot only when backfill and all visible work are
-- complete. Otherwise both periods are unknown, never a partial zero.
WITH bounds AS MATERIALIZED (
    SELECT (transaction_timestamp() AT TIME ZONE 'UTC')::date+1 AS until_day
), gate AS MATERIALIZED (
    SELECT EXISTS(SELECT 1 FROM public.flow_commerce_state WHERE singleton AND phase=4)
       AND NOT EXISTS(SELECT 1 FROM public.flow_commerce_pending) AS available
), counts AS (
    SELECT d.day>=b.until_day-$1::integer AS current,
           sum(d.purchases)::bigint AS purchases,sum(d.gross_minor)::bigint AS gross,
           sum(d.refunds)::bigint AS refunds,sum(d.refunded_minor)::bigint AS refunded,
           sum(d.swaps)::bigint AS swaps,sum(d.swapped_minor)::bigint AS swapped,
           sum(d.platform_net_minor)::bigint AS platform_net,
           sum(d.creator_net_minor)::bigint AS creator_net
    FROM public.flow_commerce_daily d CROSS JOIN bounds b CROSS JOIN gate g
    WHERE g.available AND d.day>=b.until_day-2*$1::integer AND d.day<b.until_day
    GROUP BY 1
)
SELECT g.available,coalesce(c.purchases,0)::bigint AS purchases,
       coalesce(c.gross,0)::bigint AS gross,coalesce(c.refunds,0)::bigint AS refunds,
       coalesce(c.refunded,0)::bigint AS refunded,coalesce(c.swaps,0)::bigint AS swaps,
       coalesce(c.swapped,0)::bigint AS swapped,
       (coalesce(c.gross,0)-coalesce(c.refunded,0)-coalesce(c.swapped,0))::bigint AS net,
       coalesce(c.platform_net,0)::bigint AS platform_net,
       coalesce(c.creator_net,0)::bigint AS creator_net,NULL::bigint AS recipient_net
FROM (VALUES (true),(false)) AS period(current)
CROSS JOIN gate g LEFT JOIN counts c ON c.current=period.current
ORDER BY period.current DESC
