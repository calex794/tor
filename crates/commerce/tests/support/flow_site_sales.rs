//! Test-only independent canonical oracle. No full-history scan in HTTP.
use sqlx::PgPool;
use tor_commerce::repositories::book_sales::{PgBookSales, SalesPeriod};

pub async fn assert_reconciled(pool: &PgPool) {
    let store = PgBookSales::new(pool.clone());
    let mut drained = false;
    for _ in 0..128 {
        if !store.project_site_step().await.unwrap() {
            drained = true;
            break;
        }
    }
    assert!(drained, "bounded fixture projection must drain");
    let report = store.site_report(7).await.unwrap();
    let actual = report.current.expect("fully projected current period");
    let expected: (i64, i64, i64, i64, i64, i64, i64, i64) = sqlx::query_as(
        "SELECT count(*)::bigint,coalesce(sum(f.gross_minor),0)::bigint,
                count(r.purchase_id)::bigint,coalesce(sum(r.amount_minor),0)::bigint,
                count(s.source_purchase_id)::bigint,coalesce(sum(s.source_amount_minor),0)::bigint,
                coalesce(sum(f.platform_fee_minor-coalesce(r.platform_reversal_minor,0)
                    -coalesce(s.platform_reversal_minor,0)),0)::bigint,
                coalesce(sum(f.creator_pool_minor-coalesce(r.creator_reversal_minor,0)
                    -coalesce(s.creator_reversal_minor,0)),0)::bigint
         FROM finance_chapter_postings f
         LEFT JOIN finance_direct_refund_postings r ON r.purchase_id=f.purchase_id
         LEFT JOIN finance_direct_swap_postings s ON s.source_purchase_id=f.purchase_id
         WHERE (f.created_at AT TIME ZONE 'UTC')::date >=
                   (transaction_timestamp() AT TIME ZONE 'UTC')::date-6
           AND (f.created_at AT TIME ZONE 'UTC')::date <=
                   (transaction_timestamp() AT TIME ZONE 'UTC')::date",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let (purchases, gross, refunds, refunded, swaps, swapped, platform, creator) = expected;
    assert_eq!(
        actual,
        SalesPeriod {
            purchases,
            gross_minor: gross,
            refunds,
            refunded_minor: refunded,
            swaps,
            swapped_minor: swapped,
            net_minor: gross - refunded - swapped,
            platform_net_minor: platform,
            creator_net_minor: creator,
            recipient_net_minor: None,
        }
    );
    assert!(!store.project_site_step().await.unwrap());
    assert_eq!(store.site_report(7).await.unwrap().current, Some(actual));
    assert_eq!(
        store.site_report(7).await.unwrap().previous,
        report.previous
    );
}
