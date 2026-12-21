-- The singleton state lock serializes projectors. History seeding must
-- finish before deleting any key, so live/seed overlap cannot double count.
WITH picked AS MATERIALIZED (
    SELECT kind,purchase_id FROM public.flow_commerce_pending
    ORDER BY kind,purchase_id LIMIT 256 FOR UPDATE
), facts AS MATERIALIZED (
    SELECT p.kind,p.purchase_id,(f.created_at AT TIME ZONE 'UTC')::date AS day,
           (p.kind=1)::int AS purchases,
           CASE WHEN p.kind=1 THEN f.gross_minor ELSE 0 END AS gross_minor,
           (p.kind=2)::int AS refunds,coalesce(r.amount_minor,0) AS refunded_minor,
           (p.kind=3)::int AS swaps,coalesce(s.source_amount_minor,0) AS swapped_minor,
           CASE p.kind WHEN 1 THEN f.platform_fee_minor
                       WHEN 2 THEN -r.platform_reversal_minor
                       WHEN 3 THEN -s.platform_reversal_minor END AS platform_net_minor,
           CASE p.kind WHEN 1 THEN f.creator_pool_minor
                       WHEN 2 THEN -r.creator_reversal_minor
                       WHEN 3 THEN -s.creator_reversal_minor END AS creator_net_minor
    FROM picked p JOIN public.finance_chapter_postings f ON f.purchase_id=p.purchase_id
    LEFT JOIN public.finance_direct_refund_postings r ON p.kind=2 AND r.purchase_id=p.purchase_id
    LEFT JOIN public.finance_direct_swap_postings s ON p.kind=3 AND s.source_purchase_id=p.purchase_id
    WHERE p.kind=1 OR (p.kind=2 AND r.purchase_id IS NOT NULL)
                   OR (p.kind=3 AND s.source_purchase_id IS NOT NULL)
), applied AS (
    INSERT INTO public.flow_commerce_daily AS d
        (day,purchases,gross_minor,refunds,refunded_minor,swaps,swapped_minor,
         platform_net_minor,creator_net_minor)
    SELECT day,sum(purchases),sum(gross_minor)::bigint,sum(refunds),sum(refunded_minor)::bigint,
           sum(swaps),sum(swapped_minor)::bigint,sum(platform_net_minor)::bigint,
           sum(creator_net_minor)::bigint FROM facts GROUP BY day ORDER BY day
    ON CONFLICT(day) DO UPDATE SET
        purchases=d.purchases+excluded.purchases,
        gross_minor=d.gross_minor+excluded.gross_minor,
        refunds=d.refunds+excluded.refunds,
        refunded_minor=d.refunded_minor+excluded.refunded_minor,
        swaps=d.swaps+excluded.swaps,
        swapped_minor=d.swapped_minor+excluded.swapped_minor,
        platform_net_minor=d.platform_net_minor+excluded.platform_net_minor,
        creator_net_minor=d.creator_net_minor+excluded.creator_net_minor
    RETURNING day
), removed AS (
    DELETE FROM public.flow_commerce_pending p USING facts f
    WHERE p.kind=f.kind AND p.purchase_id=f.purchase_id RETURNING p.purchase_id
)
SELECT count(*) FROM removed
