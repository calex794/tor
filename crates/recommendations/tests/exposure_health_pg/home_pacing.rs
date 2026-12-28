use super::*;

#[tokio::test]
#[ignore = "requires fresh disposable PostgreSQL18"]
async fn home_pacing_reads_only_qualified_closed_top_slot_observations() {
    let f = fixture().await;
    // The existing disposable base fixture has canonical public book 1.
    let book: i64 = sqlx::query_scalar(
        "SELECT id FROM rec_materializable_books WHERE access_level='basic' ORDER BY id LIMIT 1",
    )
    .fetch_one(&f.pool)
    .await
    .unwrap();
    let until = anchor(&f).await;
    let store = PgExposure::new(f.pool.clone());
    let scopes = [(41, book), (42, book), (43, book)];
    let missing = store.home_observation_snapshot(&scopes).await.unwrap();
    assert!(!missing.healthy);
    assert!(missing.rows.iter().all(|row| row.observed_views.is_none()));

    interval(
        &f,
        (until - 172_800) * 1000,
        until * 1000 + 902_000,
        until * 1000 + 1_800_000,
    )
    .await;
    sqlx::query(
        "INSERT INTO flow_observation_hourly
         (bucket,book_id,surface,campaign_id,slot,opportunities,rendered,views)
         SELECT to_timestamp(($1::bigint-v.age*3600)::double precision),
                $2,'home',v.campaign,v.slot,v.opportunities,v.rendered,v.views
         FROM (VALUES
           (1,41,'home_promo_strip',25,20,0),
           (2,41,'home_promo_strip',25,25,5),
           (0,41,'home_promo_strip',100,100,100),
           (25,41,'home_promo_strip',100,100,100),
           (1,41,'home_featured',100,100,100),
           (1,42,'home_promo_strip',100,79,10)
         ) AS v(age,campaign,slot,opportunities,rendered,views)",
    )
    .bind(until)
    .bind(book)
    .execute(&f.pool)
    .await
    .unwrap();
    let qualified = store.home_observation_snapshot(&scopes).await.unwrap();
    assert!(qualified.healthy);
    assert_eq!(qualified.until_epoch, until);
    assert_eq!(
        qualified
            .rows
            .iter()
            .map(|r| r.observed_views)
            .collect::<Vec<_>>(),
        vec![Some(5), None, None]
    );
    assert_eq!(
        store
            .home_observation_snapshot(&[(41, book), (41, book)])
            .await,
        Err(ExposureError::Invalid)
    );
    let too_many = (1..=257).map(|id| (id, book)).collect::<Vec<_>>();
    assert_eq!(
        store.home_observation_snapshot(&too_many).await,
        Err(ExposureError::Invalid)
    );
    let mismatched = store
        .home_observation_snapshot(&[(41, book + 1_000_000)])
        .await
        .unwrap();
    assert_eq!(mismatched.rows[0].observed_views, None);
    sqlx::query("UPDATE flow_observation_epochs SET confirmed_ms=$1")
        .bind(until * 1000 + 901_999)
        .execute(&f.pool)
        .await
        .unwrap();
    let incomplete = store.home_observation_snapshot(&scopes).await.unwrap();
    assert!(!incomplete.healthy);
    assert!(incomplete
        .rows
        .iter()
        .all(|row| row.observed_views.is_none()));
    f.cleanup().await;
}
