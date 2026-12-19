//! Independent per-Layer assertions from real checkout/revocation fixtures.
use sqlx::PgPool;
use tor_commerce::repositories::book_sales::{LayerSalesPeriod, PgBookSales};

#[path = "../support/flow_projection.rs"]
mod flow_projection;

pub(super) async fn assert_sales(pool: &PgPool, layer: i64, expected: LayerSalesPeriod) {
    let store = PgBookSales::new(pool.clone());
    const PHASE: &str = "SELECT phase FROM public.flow_layer_sales_state WHERE singleton";
    for _ in 0..128 {
        let phase: i16 = sqlx::query_scalar(PHASE).fetch_one(pool).await.unwrap();
        if phase == 3 {
            break;
        }
        assert!(store.project_layer_step().await.unwrap());
    }
    let phase: i16 = sqlx::query_scalar(PHASE).fetch_one(pool).await.unwrap();
    assert_eq!(
        phase, 3,
        "historical seeding must finish before the crash probe"
    );
    let pending = store.layer_report(7, Some(layer)).await.unwrap().unwrap();
    assert!(pending.current.is_none());
    flow_projection::assert_crash_recovery(
        pool,
        "SELECT phase FROM public.flow_layer_sales_state WHERE singleton FOR UPDATE",
        "SELECT (SELECT count(*) FROM public.flow_layer_sales_pending),
         (SELECT coalesce(jsonb_agg(to_jsonb(d) ORDER BY scope,day),'[]'::jsonb)::text
          FROM public.flow_layer_sales_daily d)",
        include_str!("../../src/repositories/book_sales/layer_project.sql"),
        store.project_layer_step(),
    )
    .await;
    let pending = store.layer_report(7, Some(layer)).await.unwrap().unwrap();
    assert!(pending.current.is_none());
    let mut actual = None;
    for _ in 0..128 {
        store.project_layer_step().await.unwrap();
        let report = store.layer_report(7, Some(layer)).await.unwrap().unwrap();
        if let Some(current) = report.current {
            actual = Some(current);
            assert_eq!(report.previous, Some(LayerSalesPeriod::default()));
            break;
        }
    }
    assert_eq!(
        actual,
        Some(expected),
        "projection must reconcile with paid terms"
    );
    let site = store.layer_report(7, None).await.unwrap().unwrap();
    let canonical: (i64, i64, i64, i64, i64, i64, i64, i64) = sqlx::query_as(
        "WITH paid AS (
             SELECT t.term_kind,t.amount_minor
             FROM public.commerce_layer_terms t
             JOIN public.reader_wallet_entries e ON e.layer_term_id=t.id
                 AND e.user_id=t.user_id AND e.kind='layer_purchase'
                 AND e.delta_minor=-t.amount_minor
             WHERE (t.purchased_at AT TIME ZONE 'UTC')::date BETWEEN
                 (transaction_timestamp() AT TIME ZONE 'UTC')::date-6
                 AND (transaction_timestamp() AT TIME ZONE 'UTC')::date
         ), revoked AS (
             SELECT reason FROM public.commerce_layer_term_revocations
             WHERE (created_at AT TIME ZONE 'UTC')::date BETWEEN
                 (transaction_timestamp() AT TIME ZONE 'UTC')::date-6
                 AND (transaction_timestamp() AT TIME ZONE 'UTC')::date
         )
         SELECT
           (SELECT count(*) FROM paid WHERE term_kind='prepaid_30d'),
           (SELECT count(*) FROM paid WHERE term_kind='lifetime'),
           (SELECT coalesce(sum(amount_minor),0)::bigint FROM paid WHERE term_kind='prepaid_30d'),
           (SELECT coalesce(sum(amount_minor),0)::bigint FROM paid WHERE term_kind='lifetime'),
           (SELECT count(*) FROM revoked WHERE reason='refund'),
           (SELECT count(*) FROM revoked WHERE reason='chargeback'),
           (SELECT count(*) FROM revoked WHERE reason='fraud'),
           (SELECT count(*) FROM revoked WHERE reason='legal_block')",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(
        site.current,
        Some(LayerSalesPeriod {
            prepaid: canonical.0,
            lifetime: canonical.1,
            prepaid_minor: canonical.2,
            lifetime_minor: canonical.3,
            refund_revocations: canonical.4,
            chargeback_revocations: canonical.5,
            fraud_revocations: canonical.6,
            legal_revocations: canonical.7,
        })
    );
    assert!(!store.project_layer_step().await.unwrap());
    let repeated = store.layer_report(7, Some(layer)).await.unwrap().unwrap();
    assert_eq!(
        repeated.current,
        Some(expected),
        "repeated projection cannot double count"
    );
}
