-- One bounded snapshot. Counts refer to retained facts, not people.
WITH bounds AS (
    SELECT (floor((extract(epoch FROM transaction_timestamp())-900)/3600)::bigint*3600000) AS until_ms,
           floor(extract(epoch FROM transaction_timestamp())*1000)::bigint AS now_ms,
           (transaction_timestamp() AT TIME ZONE 'UTC')::date AS today
), card_candidates AS MATERIALIZED (
    SELECT opportunities,rendered,views,clicks,expired_unobserved
    FROM public.flow_engine_hourly CROSS JOIN bounds
    WHERE bucket_ms>=until_ms-86400000 AND bucket_ms<until_ms
    ORDER BY bucket_ms DESC,book_id,surface,campaign_id,slot
    LIMIT 513
), cards AS (
    SELECT * FROM card_candidates LIMIT 512
), page_candidates AS MATERIALIZED (
    SELECT digest,last_ordinal,pending_count,opportunities_applied,expires_ms
    FROM public.flow_engine_pages ORDER BY expires_ms,digest LIMIT 513
), pages AS MATERIALIZED (
    SELECT * FROM page_candidates LIMIT 512
), receipts AS (
    SELECT p.*,r.total,r.pending,r.last_receipt
    FROM pages p CROSS JOIN LATERAL (
        SELECT count(*) AS total,count(*) FILTER (WHERE NOT applied) AS pending,
               coalesce(max(ordinal),0) AS last_receipt
        FROM public.flow_engine_receipts WHERE page=p.digest
    ) r
), readiness AS MATERIALIZED (
    SELECT EXISTS (SELECT 1 FROM public.flow_commerce_state
                   WHERE singleton AND phase=4)
           AND NOT EXISTS (SELECT 1 FROM public.flow_commerce_pending) AS ready
), source_candidates AS MATERIALIZED (
    SELECT f.purchase_id,(f.created_at AT TIME ZONE 'UTC')::date AS day,
           f.gross_minor,f.platform_fee_minor,f.creator_pool_minor
    FROM public.finance_chapter_postings f CROSS JOIN bounds b CROSS JOIN readiness q
    WHERE q.ready AND f.created_at >= ((b.today-6)::timestamp AT TIME ZONE 'UTC')
                  AND f.created_at < ((b.today+1)::timestamp AT TIME ZONE 'UTC')
    ORDER BY f.purchase_id DESC LIMIT 4097
), comparable AS MATERIALIZED (
    SELECT ready AND (SELECT count(*) FROM source_candidates)<=4096 AS ready
    FROM readiness
), canonical AS (
    SELECT f.day,count(*) AS purchases,sum(f.gross_minor) AS gross_minor,
           count(r.purchase_id) AS refunds,coalesce(sum(r.amount_minor),0) AS refunded_minor,
           count(s.source_purchase_id) AS swaps,coalesce(sum(s.source_amount_minor),0) AS swapped_minor,
           sum(f.platform_fee_minor::numeric-coalesce(r.platform_reversal_minor,0)
               -coalesce(s.platform_reversal_minor,0)) AS platform_net_minor,
           sum(f.creator_pool_minor::numeric-coalesce(r.creator_reversal_minor,0)
               -coalesce(s.creator_reversal_minor,0)) AS creator_net_minor
    FROM source_candidates f CROSS JOIN comparable q
    LEFT JOIN public.finance_direct_refund_postings r ON r.purchase_id=f.purchase_id
    LEFT JOIN public.finance_direct_swap_postings s ON s.source_purchase_id=f.purchase_id
    WHERE q.ready GROUP BY f.day
), saved AS (
    SELECT d.* FROM public.flow_commerce_daily d CROSS JOIN bounds b CROSS JOIN comparable q
    WHERE q.ready AND d.day BETWEEN b.today-6 AND b.today
), daily_comparison AS (
    SELECT c.day IS NULL OR d.day IS NULL OR
           ROW(c.purchases,c.gross_minor,c.refunds,c.refunded_minor,c.swaps,c.swapped_minor,
               c.platform_net_minor,c.creator_net_minor)
           IS DISTINCT FROM
           ROW(d.purchases,d.gross_minor::numeric,d.refunds,d.refunded_minor::numeric,
               d.swaps,d.swapped_minor::numeric,d.platform_net_minor::numeric,d.creator_net_minor::numeric)
           AS bad
    FROM canonical c FULL OUTER JOIN saved d USING(day)
), report(check_id,examined,findings,limited,state) AS (
    SELECT 'flow_card_bounds',count(*),
           count(*) FILTER (WHERE opportunities<0 OR rendered<0 OR views<0 OR clicks<0
               OR expired_unobserved<0 OR rendered>opportunities OR views>rendered
               OR clicks>rendered OR expired_unobserved>opportunities),
           (SELECT count(*)>512 FROM card_candidates),'observed' FROM cards
    UNION ALL
    SELECT 'flow_receipt_consistency',count(*),
           count(*) FILTER (WHERE pending_count<>pending OR last_ordinal<>total
                                      OR last_ordinal<>last_receipt),
           (SELECT count(*)>512 FROM page_candidates),'observed' FROM receipts
    UNION ALL
    SELECT 'flow_expired_work',count(*),
           count(*) FILTER (WHERE expires_ms<now_ms-300000
                               AND (NOT opportunities_applied OR pending_count>0)),
           (SELECT count(*)>512 FROM page_candidates),'attention' FROM pages CROSS JOIN bounds
    UNION ALL
    SELECT 'flow_direct_daily',count(*),
           CASE WHEN (SELECT ready FROM comparable) THEN count(*) FILTER (WHERE bad) END,
           (SELECT count(*)>4096 FROM source_candidates),
           CASE WHEN NOT (SELECT ready FROM readiness) THEN 'pending'
                WHEN NOT (SELECT ready FROM comparable) THEN 'incomplete'
                ELSE 'observed' END
    FROM daily_comparison
)
SELECT row_to_json(report) FROM report ORDER BY check_id;
