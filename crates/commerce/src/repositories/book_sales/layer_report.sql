WITH bounds AS MATERIALIZED (
    SELECT (transaction_timestamp() AT TIME ZONE 'UTC')::date+1 AS until_day
), gate AS MATERIALIZED (
    SELECT EXISTS(SELECT 1 FROM public.flow_layer_sales_state WHERE singleton AND phase=3)
       AND NOT EXISTS(SELECT 1 FROM public.flow_layer_sales_pending) AS available
), counts AS (
    SELECT d.day>=b.until_day-$1::integer AS current,
           sum(d.prepaid)::bigint AS prepaid,sum(d.lifetime)::bigint AS lifetime,
           sum(d.prepaid_minor)::bigint AS prepaid_minor,sum(d.lifetime_minor)::bigint AS lifetime_minor,
           sum(d.refund_revocations)::bigint AS refund_revocations,
           sum(d.chargeback_revocations)::bigint AS chargeback_revocations,
           sum(d.fraud_revocations)::bigint AS fraud_revocations,
           sum(d.legal_revocations)::bigint AS legal_revocations
    FROM public.flow_layer_sales_daily d CROSS JOIN bounds b CROSS JOIN gate g
    WHERE g.available AND d.scope=$2 AND d.day>=b.until_day-2*$1::integer AND d.day<b.until_day
    GROUP BY 1
)
SELECT g.available,coalesce(c.prepaid,0)::bigint AS prepaid,
       coalesce(c.lifetime,0)::bigint AS lifetime,
       coalesce(c.prepaid_minor,0)::bigint AS prepaid_minor,
       coalesce(c.lifetime_minor,0)::bigint AS lifetime_minor,
       coalesce(c.refund_revocations,0)::bigint AS refund_revocations,
       coalesce(c.chargeback_revocations,0)::bigint AS chargeback_revocations,
       coalesce(c.fraud_revocations,0)::bigint AS fraud_revocations,
       coalesce(c.legal_revocations,0)::bigint AS legal_revocations
FROM (VALUES (true),(false)) AS period(current)
CROSS JOIN gate g LEFT JOIN counts c ON c.current=period.current
ORDER BY period.current DESC
