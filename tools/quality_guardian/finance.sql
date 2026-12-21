-- Sample the most recent 512 authoritative records per family; not a balance
-- sheet or a statement of external payment settlement.
WITH sale_candidates AS MATERIALIZED (
    SELECT * FROM public.finance_chapter_postings ORDER BY purchase_id DESC LIMIT 513
), sales AS (
    SELECT * FROM sale_candidates LIMIT 512
), sale_checks AS (
    SELECT f.purchase_id,
           p.id IS NULL OR p.amount_minor IS DISTINCT FROM f.gross_minor
           OR p.currency IS DISTINCT FROM f.currency
           OR pc.amount_minor IS DISTINCT FROM f.platform_fee_minor
           OR f.gross_minor::numeric<>f.platform_fee_minor::numeric+f.creator_pool_minor
           OR coalesce(e.total,0)<>f.creator_pool_minor
           OR j.debits<>1 OR j.matching<>1 AS bad
    FROM sales f
    LEFT JOIN public.chapter_purchase_facts p ON p.id=f.purchase_id
    LEFT JOIN public.finance_platform_credits pc ON pc.purchase_id=f.purchase_id
    CROSS JOIN LATERAL (
        SELECT sum(amount_minor) AS total FROM public.finance_creator_earnings
        WHERE purchase_id=f.purchase_id
    ) e
    CROSS JOIN LATERAL (
        SELECT count(*) AS debits,
               count(*) FILTER (WHERE user_id=p.user_id AND delta_minor=-f.gross_minor) AS matching
        FROM public.reader_wallet_entries
        WHERE purchase_id=f.purchase_id AND kind='chapter_purchase'
    ) j
), refund_candidates AS MATERIALIZED (
    SELECT * FROM public.finance_direct_refund_postings ORDER BY purchase_id DESC LIMIT 513
), refunds AS (
    SELECT * FROM refund_candidates LIMIT 512
), refund_checks AS (
    SELECT r.purchase_id,
           f.purchase_id IS NULL OR r.amount_minor IS DISTINCT FROM f.gross_minor
           OR r.platform_reversal_minor IS DISTINCT FROM f.platform_fee_minor
           OR r.creator_reversal_minor IS DISTINCT FROM f.creator_pool_minor
           OR v.reason IS DISTINCT FROM 'refund'
           OR v.reversal_reference IS DISTINCT FROM r.reversal_reference
           OR coalesce(e.total,0)<>r.creator_reversal_minor
           OR j.credits<>1 OR j.matching<>1 AS bad
    FROM refunds r
    LEFT JOIN public.finance_chapter_postings f ON f.purchase_id=r.purchase_id
    LEFT JOIN public.chapter_purchase_revocations v ON v.purchase_id=r.purchase_id
    CROSS JOIN LATERAL (
        SELECT sum(amount_minor) AS total FROM public.finance_direct_refund_creator_reversals
        WHERE purchase_id=r.purchase_id
    ) e
    CROSS JOIN LATERAL (
        SELECT count(*) AS credits,
               count(*) FILTER (WHERE user_id=r.buyer_user_id AND delta_minor=r.amount_minor
                                  AND reference=r.reversal_reference) AS matching
        FROM public.reader_wallet_entries
        WHERE purchase_id=r.purchase_id AND kind='chapter_refund'
    ) j
), wallet_candidates AS MATERIALIZED (
    SELECT user_id,balance_minor FROM public.reader_wallet_accounts ORDER BY user_id DESC LIMIT 513
), wallets AS (
    SELECT * FROM wallet_candidates LIMIT 512
), wallet_checks AS (
    SELECT w.balance_minor,j.balance_after_minor
    FROM wallets w LEFT JOIN LATERAL (
        SELECT balance_after_minor FROM public.reader_wallet_entries e
        WHERE e.user_id=w.user_id ORDER BY id DESC LIMIT 1
    ) j ON true
), credit_candidates AS MATERIALIZED (
    SELECT * FROM public.finance_creator_wallet_credits
    ORDER BY purchase_id DESC,user_id DESC LIMIT 513
), credits AS (
    SELECT * FROM credit_candidates LIMIT 512
), credit_checks AS (
    SELECT c.purchase_id,
           e.amount_minor IS DISTINCT FROM c.amount_minor
           OR j.kind IS DISTINCT FROM 'creator_earning_credit'
           OR j.user_id IS DISTINCT FROM c.user_id
           OR j.delta_minor IS DISTINCT FROM c.amount_minor AS bad
    FROM credits c LEFT JOIN public.finance_creator_earnings e
      ON (e.purchase_id,e.user_id)=(c.purchase_id,c.user_id)
    LEFT JOIN public.reader_wallet_entries j ON j.id=c.wallet_entry_id
), purchase_candidates AS MATERIALIZED (
    SELECT id,user_id,chapter_id,version_id FROM public.chapter_purchase_facts
    ORDER BY id DESC LIMIT 513
), purchases AS (
    SELECT * FROM purchase_candidates LIMIT 512
), rights_checks AS (
    SELECT p.id, v.purchase_id IS NULL AND
           (l.purchase_id IS DISTINCT FROM p.id OR l.active_version_id IS DISTINCT FROM p.version_id) AS bad
    FROM purchases p LEFT JOIN public.chapter_purchase_revocations v ON v.purchase_id=p.id
    LEFT JOIN public.library_purchased_chapters l ON (l.user_id,l.chapter_id)=(p.user_id,p.chapter_id)
), layer_candidates AS MATERIALIZED (
    SELECT id FROM public.commerce_layer_terms ORDER BY id DESC LIMIT 513
), layers AS (
    SELECT * FROM layer_candidates LIMIT 512
), report(check_id,examined,findings,limited,state) AS (
    SELECT 'finance_sale_evidence',count(*),count(*) FILTER (WHERE bad),
           (SELECT count(*)>512 FROM sale_candidates),'observed' FROM sale_checks
    UNION ALL
    SELECT 'finance_refund_evidence',count(*),count(*) FILTER (WHERE bad),
           (SELECT count(*)>512 FROM refund_candidates),'observed' FROM refund_checks
    UNION ALL
    SELECT 'finance_wallet_tail',count(balance_after_minor),
           count(*) FILTER (WHERE balance_after_minor IS NOT NULL AND balance_minor<>balance_after_minor),
           (SELECT count(*)>512 FROM wallet_candidates),'observed' FROM wallet_checks
    UNION ALL
    SELECT 'finance_wallet_without_witness',count(*),
           count(*) FILTER (WHERE balance_after_minor IS NULL AND balance_minor>0),
           (SELECT count(*)>512 FROM wallet_candidates),'attention' FROM wallet_checks
    UNION ALL
    SELECT 'finance_creator_wallet_credit',count(*),count(*) FILTER (WHERE bad),
           (SELECT count(*)>512 FROM credit_candidates),'observed' FROM credit_checks
    UNION ALL
    SELECT 'finance_unrevoked_purchase_pin',count(*),count(*) FILTER (WHERE bad),
           (SELECT count(*)>512 FROM purchase_candidates),'observed' FROM rights_checks
    UNION ALL
    SELECT 'finance_layer_wallet_evidence',count(*),
           count(*) FILTER (WHERE NOT public.d05_layer_term_has_wallet_evidence(id)),
           (SELECT count(*)>512 FROM layer_candidates),'observed' FROM layers
)
SELECT row_to_json(report) FROM report ORDER BY check_id;
