WITH picked AS MATERIALIZED (
    (SELECT id AS term_id FROM public.commerce_layer_terms
     WHERE $1::smallint=1 AND id>$2 AND id<=$3 ORDER BY id LIMIT 256)
    UNION ALL
    (SELECT term_id FROM public.commerce_layer_term_revocations
     WHERE $1::smallint=2 AND term_id>$2 AND term_id<=$3 ORDER BY term_id LIMIT 256)
), queued AS (
    INSERT INTO public.flow_layer_sales_pending(kind,term_id)
    SELECT $1,term_id FROM picked ON CONFLICT DO NOTHING RETURNING term_id
)
SELECT count(*) AS scanned,coalesce(max(term_id),$2) AS last_id FROM picked
