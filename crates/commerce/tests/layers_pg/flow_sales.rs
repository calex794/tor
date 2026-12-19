//! Independent per-Layer assertions from real checkout/revocation fixtures.
use sqlx::PgPool;
use tor_commerce::repositories::book_sales::{LayerSalesPeriod, PgBookSales};

pub(super) async fn assert_sales(pool: &PgPool, layer: i64, expected: LayerSalesPeriod) {
    let store = PgBookSales::new(pool.clone());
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
    let site = store.layer_report(7, None).await.unwrap();
    if let Some(current) = site.unwrap().current {
        assert!(current.prepaid >= expected.prepaid);
        assert!(current.lifetime >= expected.lifetime);
        assert!(current.prepaid_minor >= expected.prepaid_minor);
        assert!(current.lifetime_minor >= expected.lifetime_minor);
        assert!(current.refund_revocations >= expected.refund_revocations);
    }
    store.project_layer_step().await.unwrap();
    let repeated = store.layer_report(7, Some(layer)).await.unwrap().unwrap();
    if let Some(current) = repeated.current {
        assert_eq!(current, expected, "repeated projection cannot double count");
    }
}
