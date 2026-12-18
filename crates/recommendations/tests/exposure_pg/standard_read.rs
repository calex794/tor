//! Standalone source isolation: legacy rows deliberately contain unrelated
//! sentinel counts. They must never appear in the compact reporting path.
use super::*;

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn compact_read_authority_isolated_from_legacy_rows_and_health() {
    let f = Fixture::new(1).await;
    let compact = f.store.clone().with_compact_reads(true);
    let mut filter = f.filter();
    filter.days = 1;
    let before = compact
        .signal_summary_closed_with_health(1)
        .await
        .unwrap()
        .0;
    let book = f.books[0];
    sqlx::query(
        "INSERT INTO flow_observation_hourly(bucket,book_id,surface,opportunities,rendered,views)
         VALUES(to_timestamp(($1::bigint-7200)::double precision),$2,'home',999,999,999)",
    )
    .bind(before.until_epoch)
    .bind(book)
    .execute(&f.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO flow_engine_hourly(bucket_ms,book_id,surface,campaign_id,slot,
            opportunities,rendered,views,clicks,duplicate_bits)
         VALUES(($1::bigint-7200)*1000,$2,'home',0,'',30,29,8,2,3),
               (($1::bigint-93600)*1000,$2,'home',0,'',40,38,10,1,7),
               (($1::bigint-7200)*1000,$2,'home',712,'home_promo_strip',25,24,6,1,2)",
    )
    .bind(before.until_epoch)
    .bind(book)
    .execute(&f.pool)
    .await
    .unwrap();
    let (report, health) = compact.report_closed_with_health(&filter).await.unwrap();
    assert_eq!(
        (
            report.current.opportunities,
            report.current.rendered,
            report.current.views,
            report.current.clicks,
            report.current.replayed,
        ),
        (55, 53, 14, 3, 5)
    );
    assert_eq!(
        (report.previous.opportunities, report.previous.views),
        (40, 10)
    );
    assert_eq!(report.placements.len(), 2);
    assert_eq!(report.rows[0].counts, report.current);
    assert!(!health.current.complete(1));
    assert!(!health.previous.complete(1));

    let mut campaign = filter.clone();
    campaign.campaign = Some(712);
    campaign.editorial = Some(true);
    let (promotion, _) = compact
        .report_campaign_book_closed_with_health(&campaign, book)
        .await
        .unwrap();
    assert_eq!(promotion.current.opportunities, 25);
    assert_eq!(promotion.current.views, 6);
    let (global, global_health) = compact.signal_summary_closed_with_health(1).await.unwrap();
    assert_eq!(global.current.views - before.current.views, 14);
    assert_eq!(global.current.replayed - before.current.replayed, 5);
    assert!(!global_health.current.complete(1));
    let (policy_summary, policy_health) = compact.signal_summary_for_policy(1).await.unwrap();
    assert!(policy_summary.is_none());
    assert!(!policy_health.current.complete(1));

    let discovery = compact.home_discovery_snapshot(&[book]).await.unwrap();
    assert!(!discovery.healthy);
    assert_eq!(discovery.rows[0].observed_views, None);
    let underexposed = compact.home_underexposed_snapshot().await.unwrap();
    assert!(!underexposed.healthy);
    assert!(underexposed.rows.is_empty());
    let pacing = compact
        .home_observation_snapshot(&[(712, book)])
        .await
        .unwrap();
    assert!(!pacing.healthy);
    assert_eq!(pacing.rows[0].observed_views, None);

    let old = f.store.report_closed(&filter).await.unwrap();
    assert_eq!(
        old.current.views, 999,
        "historical source remains independently readable"
    );
    sqlx::query("DELETE FROM flow_engine_hourly WHERE book_id=$1")
        .bind(book)
        .execute(&f.pool)
        .await
        .unwrap();
    f.cleanup().await;
}
