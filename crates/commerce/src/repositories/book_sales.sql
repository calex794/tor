-- Two UTC posting cohorts, including the current partial day.
-- The hard sentinel is before reversal joins. Never extrapolate a prefix.
WITH bounds AS MATERIALIZED (
    SELECT ((transaction_timestamp() AT TIME ZONE 'UTC')::date+1)
               AS until_day,transaction_timestamp() AS captured
), picked AS MATERIALIZED (
    SELECT f.purchase_id,f.gross_minor,f.platform_fee_minor,f.creator_pool_minor,
           (f.created_at AT TIME ZONE 'UTC')::date >= b.until_day-$2::integer AS current
    FROM public.finance_chapter_postings f CROSS JOIN bounds b
    WHERE f.book_id=$1
      AND f.created_at>=(b.until_day-2*$2::integer)::timestamp AT TIME ZONE 'UTC'
      AND f.created_at<=b.captured
    ORDER BY f.created_at,f.purchase_id LIMIT 4097
), gate AS MATERIALIZED (
    SELECT count(*)<=4096 AS available FROM picked
), qualified AS MATERIALIZED (
    SELECT p.* FROM picked p CROSS JOIN gate g WHERE g.available
), counts AS (
    SELECT p.current,count(*) AS purchases,
           sum(p.gross_minor)::bigint AS gross,
           count(r.purchase_id) AS refunds,coalesce(sum(r.amount_minor),0)::bigint AS refunded,
           count(s.source_purchase_id) AS swaps,coalesce(sum(s.source_amount_minor),0)::bigint AS swapped,
           sum(p.platform_fee_minor-coalesce(r.platform_reversal_minor,0)
               -coalesce(s.platform_reversal_minor,0))::bigint AS platform_net,
           sum(p.creator_pool_minor-coalesce(r.creator_reversal_minor,0)
               -coalesce(s.creator_reversal_minor,0))::bigint AS creator_net,
           sum(coalesce(e.amount_minor,0)-coalesce(er.amount_minor,0)
               -coalesce(es.amount_minor,0))::bigint AS recipient_net
    FROM qualified p
    LEFT JOIN public.finance_direct_refund_postings r ON r.purchase_id=p.purchase_id
    LEFT JOIN public.finance_direct_swap_postings s ON s.source_purchase_id=p.purchase_id
    LEFT JOIN public.finance_creator_earnings e ON e.purchase_id=p.purchase_id AND e.user_id=$3
    LEFT JOIN public.finance_direct_refund_creator_reversals er
        ON er.purchase_id=e.purchase_id AND er.user_id=e.user_id
    LEFT JOIN public.finance_direct_swap_creator_reversals es
        ON es.source_purchase_id=e.purchase_id AND es.user_id=e.user_id
    GROUP BY p.current
)
SELECT g.available,coalesce(c.purchases,0)::bigint AS purchases,
       coalesce(c.gross,0)::bigint AS gross,
       coalesce(c.refunds,0)::bigint AS refunds,coalesce(c.refunded,0)::bigint AS refunded,
       coalesce(c.swaps,0)::bigint AS swaps,coalesce(c.swapped,0)::bigint AS swapped,
       (coalesce(c.gross,0)-coalesce(c.refunded,0)-coalesce(c.swapped,0))::bigint AS net,
       coalesce(c.platform_net,0)::bigint AS platform_net,
       coalesce(c.creator_net,0)::bigint AS creator_net,
       CASE WHEN $3::bigint IS NOT NULL THEN coalesce(c.recipient_net,0)::bigint END AS recipient_net
FROM (VALUES (true),(false)) AS period(current)
CROSS JOIN gate g LEFT JOIN counts c ON c.current=period.current
ORDER BY period.current DESC
