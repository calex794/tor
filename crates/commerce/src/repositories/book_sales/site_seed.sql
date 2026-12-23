-- A single source is active for each phase. All keys are indexed.
WITH picked AS MATERIALIZED (
    (SELECT purchase_id FROM public.finance_chapter_postings
     WHERE $1::smallint=1 AND purchase_id>$2 AND purchase_id<=$3
     ORDER BY purchase_id LIMIT 256)
    UNION ALL
    (SELECT purchase_id FROM public.finance_direct_refund_postings
     WHERE $1::smallint=2 AND purchase_id>$2 AND purchase_id<=$3
     ORDER BY purchase_id LIMIT 256)
    UNION ALL
    (SELECT source_purchase_id AS purchase_id FROM public.finance_direct_swap_postings
     WHERE $1::smallint=3 AND source_purchase_id>$2 AND source_purchase_id<=$3
     ORDER BY source_purchase_id LIMIT 256)
), queued AS (
    INSERT INTO public.flow_commerce_pending(kind,purchase_id)
    SELECT $1,purchase_id FROM picked ON CONFLICT DO NOTHING RETURNING purchase_id
)
SELECT count(*) AS scanned,coalesce(max(purchase_id),$2) AS last_id FROM picked
