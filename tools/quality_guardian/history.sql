-- Opt-in. Use the same read-only snapshot and statement budget as the sample.
-- Only compare journal transitions with a known predecessor. Legacy opening
-- balances cannot be reconstructed by assuming a zero initial balance.
WITH journal AS (
    SELECT user_id,id,delta_minor,balance_after_minor,
           lead(balance_after_minor) OVER w AS prior,
           row_number() OVER w AS newest
    FROM public.reader_wallet_entries
    WINDOW w AS (PARTITION BY user_id ORDER BY id DESC)
), tails AS (
    SELECT a.balance_minor,j.balance_after_minor
    FROM public.reader_wallet_accounts a LEFT JOIN journal j
      ON j.user_id=a.user_id AND j.newest=1
), allocations AS (
    SELECT purchase_id,sum(amount_minor) AS total
    FROM public.finance_creator_earnings GROUP BY purchase_id
), debits AS (
    SELECT purchase_id,count(*) AS entries,min(user_id) AS buyer,
           sum(delta_minor::numeric) AS delta
    FROM public.reader_wallet_entries
    WHERE kind='chapter_purchase' GROUP BY purchase_id
), sales AS (
    SELECT p.id IS NULL OR p.currency IS DISTINCT FROM f.currency
           OR f.gross_minor IS DISTINCT FROM p.amount_minor
           OR pc.amount_minor IS DISTINCT FROM f.platform_fee_minor
           OR f.gross_minor::numeric<>f.platform_fee_minor::numeric+f.creator_pool_minor
           OR coalesce(a.total,0)<>f.creator_pool_minor
           OR d.entries IS DISTINCT FROM 1 OR d.buyer IS DISTINCT FROM p.user_id
           OR d.delta IS DISTINCT FROM -f.gross_minor::numeric AS bad
    FROM public.finance_chapter_postings f
    LEFT JOIN public.chapter_purchase_facts p ON p.id=f.purchase_id
    LEFT JOIN public.finance_platform_credits pc ON pc.purchase_id=f.purchase_id
    LEFT JOIN allocations a ON a.purchase_id=f.purchase_id
    LEFT JOIN debits d ON d.purchase_id=f.purchase_id
), lines AS (
    -- Compare individual recipients against the immutable earning. A balanced
    -- total alone cannot expose two recipients with interchanged amounts.
    SELECT e.share_percent IS DISTINCT FROM l.share_percent
           OR (r.purchase_id IS NOT NULL AND s.source_purchase_id IS NOT NULL)
           OR (r.purchase_id IS NOT NULL AND rr.amount_minor IS DISTINCT FROM e.amount_minor)
           OR (s.source_purchase_id IS NOT NULL AND sr.amount_minor IS DISTINCT FROM e.amount_minor)
           OR (c.wallet_entry_id IS NOT NULL AND
                (c.amount_minor IS DISTINCT FROM e.amount_minor
                 OR j.kind IS DISTINCT FROM 'creator_earning_credit'
                 OR j.user_id IS DISTINCT FROM e.user_id
                 OR j.delta_minor IS DISTINCT FROM e.amount_minor)) AS bad
    FROM public.finance_creator_earnings e
    LEFT JOIN public.chapter_purchase_share_lines l USING(purchase_id,user_id)
    LEFT JOIN public.finance_direct_refund_postings r ON r.purchase_id=e.purchase_id
    LEFT JOIN public.finance_direct_swap_postings s ON s.source_purchase_id=e.purchase_id
    LEFT JOIN public.finance_direct_refund_creator_reversals rr
      ON (rr.purchase_id,rr.user_id)=(e.purchase_id,e.user_id)
    LEFT JOIN public.finance_direct_swap_creator_reversals sr
      ON (sr.source_purchase_id,sr.user_id)=(e.purchase_id,e.user_id)
    LEFT JOIN public.finance_creator_wallet_credits c
      ON (c.purchase_id,c.user_id)=(e.purchase_id,e.user_id)
    LEFT JOIN public.reader_wallet_entries j ON j.id=c.wallet_entry_id
), report(check_id,examined,findings,limited,state) AS (
    SELECT 'history_wallet_transitions',count(prior),
           count(*) FILTER (WHERE prior IS NOT NULL AND
                            prior::numeric+delta_minor<>balance_after_minor),
           false,'observed' FROM journal
    UNION ALL
    SELECT 'history_wallet_tails',count(balance_after_minor),
           count(*) FILTER (WHERE balance_after_minor IS NOT NULL
                            AND balance_minor<>balance_after_minor),
           false,'observed' FROM tails
    UNION ALL
    SELECT 'history_wallet_without_witness',count(*),
           count(*) FILTER (WHERE balance_after_minor IS NULL AND balance_minor>0),
           false,'attention' FROM tails
    UNION ALL
    SELECT 'history_sale_evidence',count(*),count(*) FILTER (WHERE bad),
           false,'observed' FROM sales
    UNION ALL
    SELECT 'history_creator_lines',count(*),count(*) FILTER (WHERE bad),
           false,'observed' FROM lines
)
SELECT row_to_json(report) FROM report ORDER BY check_id;
