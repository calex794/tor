use super::*;

#[tokio::test]
#[ignore = "requires fresh disposable PostgreSQL18"]
async fn home_discovery_requires_complete_organic_observation_evidence() {
    let f = fixture().await;
    let book: i64 = sqlx::query_scalar(
        "SELECT id FROM rec_materializable_books WHERE access_level='basic' ORDER BY id LIMIT 1",
    )
    .fetch_one(&f.pool)
    .await
    .unwrap();
    let absent = i64::MAX;
    let until = anchor(&f).await;
    let store = PgExposure::new(f.pool.clone());
    let scope = [absent, book];
    let unknown = store.home_discovery_snapshot(&scope).await.unwrap();
    assert!(!unknown.healthy);
    let global = store.home_underexposed_snapshot().await.unwrap();
    assert!(!global.healthy);
    assert!(global.rows.is_empty());
    assert!(unknown.rows.iter().all(|row| !row.is_underexposed()));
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
                $2,v.surface,v.campaign,v.slot,v.opportunities,v.rendered,v.views
         FROM (VALUES
           (1,'home',0,'',25,20,0),
           (2,'home',0,'',25,20,4),
           (0,'home',0,'',100,100,100),
           (25,'home',0,'',100,100,100),
           (1,'home',41,'home_promo_strip',100,100,100),
           (1,'search',0,'',100,100,100)
         ) AS v(age,surface,campaign,slot,opportunities,rendered,views)",
    )
    .bind(until)
    .bind(book)
    .execute(&f.pool)
    .await
    .unwrap();
    let known = store.home_discovery_snapshot(&scope).await.unwrap();
    assert!(known.healthy);
    assert_eq!(known.until_epoch, until);
    assert_eq!(known.rows[0].book_id, book);
    assert_eq!(known.rows[0].observed_views, Some(4));
    assert!(known.rows[0].is_underexposed());
    assert_eq!(known.rows[1].book_id, absent);
    assert_eq!(known.rows[1].observed_views, None);
    assert!(!known.rows[1].is_underexposed());
    let global = store.home_underexposed_snapshot().await.unwrap();
    assert!(global.healthy);
    assert_eq!(global.until_epoch, until);
    assert_eq!(global.rows, vec![known.rows[0].clone()]);

    sqlx::query("UPDATE flow_observation_hourly SET views=5 WHERE campaign_id=0 AND surface='home' AND bucket=to_timestamp(($1::bigint-7200)::double precision)")
        .bind(until)
        .execute(&f.pool)
        .await
        .unwrap();
    let observed = store.home_discovery_snapshot(&scope).await.unwrap();
    assert_eq!(observed.rows[0].observed_views, Some(5));
    assert!(!observed.rows[0].is_underexposed());
    assert!(store
        .home_underexposed_snapshot()
        .await
        .unwrap()
        .rows
        .is_empty());
    sqlx::query("UPDATE flow_observation_hourly SET rendered=19,views=0 WHERE campaign_id=0 AND surface='home' AND bucket<to_timestamp($1::double precision)")
        .bind(until)
        .execute(&f.pool)
        .await
        .unwrap();
    let insufficient = store.home_discovery_snapshot(&scope).await.unwrap();
    assert_eq!(insufficient.rows[0].observed_views, None);
    assert!(store
        .home_underexposed_snapshot()
        .await
        .unwrap()
        .rows
        .is_empty());

    assert_eq!(
        store.home_discovery_snapshot(&[book, book]).await,
        Err(ExposureError::Invalid)
    );
    assert_eq!(
        store.home_discovery_snapshot(&[0]).await,
        Err(ExposureError::Invalid)
    );
    let too_many = (1..=513).collect::<Vec<_>>();
    assert_eq!(
        store.home_discovery_snapshot(&too_many).await,
        Err(ExposureError::Invalid)
    );
    sqlx::query("UPDATE flow_observation_epochs SET confirmed_ms=$1")
        .bind(until * 1000 + 901_999)
        .execute(&f.pool)
        .await
        .unwrap();
    let incomplete = store.home_discovery_snapshot(&scope).await.unwrap();
    assert!(!incomplete.healthy);
    assert!(incomplete
        .rows
        .iter()
        .all(|row| row.observed_views.is_none()));
    let global = store.home_underexposed_snapshot().await.unwrap();
    assert!(!global.healthy);
    assert!(global.rows.is_empty());
    f.cleanup().await;
}
