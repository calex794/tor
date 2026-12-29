-- Canonical terms are immutable and have a deferred wallet/command proof.
-- Confirm the exact original debit; never treat revocations as cash refunds.
WITH picked AS MATERIALIZED (
    SELECT kind,term_id FROM public.flow_layer_sales_pending
    ORDER BY kind,term_id LIMIT 256 FOR UPDATE
), facts AS MATERIALIZED (
    SELECT p.kind,p.term_id,t.layer_id,
           (CASE WHEN p.kind=1 THEN t.purchased_at ELSE r.created_at END
             AT TIME ZONE 'UTC')::date AS day,
           (p.kind=1 AND t.term_kind='prepaid_30d')::int AS prepaid,
           (p.kind=1 AND t.term_kind='lifetime')::int AS lifetime,
           CASE WHEN p.kind=1 AND t.term_kind='prepaid_30d' THEN t.amount_minor ELSE 0 END AS prepaid_minor,
           CASE WHEN p.kind=1 AND t.term_kind='lifetime' THEN t.amount_minor ELSE 0 END AS lifetime_minor,
           coalesce((p.kind=2 AND r.reason='refund')::int,0) AS refund_revocations,
           coalesce((p.kind=2 AND r.reason='chargeback')::int,0) AS chargeback_revocations,
           coalesce((p.kind=2 AND r.reason='fraud')::int,0) AS fraud_revocations,
           coalesce((p.kind=2 AND r.reason='legal_block')::int,0) AS legal_revocations
    FROM picked p JOIN public.commerce_layer_terms t ON t.id=p.term_id
    JOIN public.reader_wallet_entries e ON e.layer_term_id=t.id
        AND e.user_id=t.user_id AND e.kind='layer_purchase' AND e.delta_minor=-t.amount_minor
    LEFT JOIN public.commerce_layer_term_revocations r ON p.kind=2 AND r.term_id=p.term_id
    WHERE p.kind=1 OR (p.kind=2 AND r.term_id IS NOT NULL)
), applied AS (
    INSERT INTO public.flow_layer_sales_daily AS d
        (scope,day,prepaid,lifetime,prepaid_minor,lifetime_minor,
         refund_revocations,chargeback_revocations,fraud_revocations,legal_revocations)
    SELECT s.scope,f.day,sum(f.prepaid),sum(f.lifetime),
           sum(f.prepaid_minor)::bigint,sum(f.lifetime_minor)::bigint,
           sum(f.refund_revocations),sum(f.chargeback_revocations),
           sum(f.fraud_revocations),sum(f.legal_revocations)
    FROM facts f CROSS JOIN LATERAL (VALUES (0::bigint),(f.layer_id)) s(scope)
    GROUP BY s.scope,f.day ORDER BY s.scope,f.day
    ON CONFLICT(scope,day) DO UPDATE SET
        prepaid=d.prepaid+excluded.prepaid,
        lifetime=d.lifetime+excluded.lifetime,
        prepaid_minor=d.prepaid_minor+excluded.prepaid_minor,
        lifetime_minor=d.lifetime_minor+excluded.lifetime_minor,
        refund_revocations=d.refund_revocations+excluded.refund_revocations,
        chargeback_revocations=d.chargeback_revocations+excluded.chargeback_revocations,
        fraud_revocations=d.fraud_revocations+excluded.fraud_revocations,
        legal_revocations=d.legal_revocations+excluded.legal_revocations
    RETURNING scope,day
), removed AS (
    DELETE FROM public.flow_layer_sales_pending p USING facts f
    WHERE p.kind=f.kind AND p.term_id=f.term_id RETURNING p.term_id
)
SELECT count(*) FROM removed
