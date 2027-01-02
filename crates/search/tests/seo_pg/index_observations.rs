//! Exact durable daily reservation and scope separation; no provider network.
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use std::str::FromStr;
use tor_search::{
    domain::seo_analytics::{IndexObservation, Provider, SeoAnalyticsError, SourceKey},
    repositories::seo_analytics::PgSeoAnalytics,
    PgSearch,
};

const ORIGIN: &str = "https://flow-index-ci.test";

fn source_key(provider: Provider, origin: &str) -> SourceKey {
    SourceKey {
        provider,
        property: match provider {
            Provider::Google => format!("{origin}/"),
            Provider::Yandex => format!("https:{}:443", origin.trim_start_matches("https://")),
        },
        origin: origin.into(),
    }
}

#[tokio::test]
#[ignore = "requires isolated tor_ci PostgreSQL and current migrations"]
async fn flow_index_observation_is_daily_fenced_and_provider_scoped() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let options = PgConnectOptions::from_str(&url).unwrap();
    assert_eq!(options.get_host(), "127.0.0.1");
    assert_eq!(options.get_port(), 5432);
    assert_eq!(options.get_database(), Some("tor_ci"));
    assert_eq!(options.get_username(), "tor_app");
    let pool = PgPoolOptions::new()
        .max_connections(3)
        .connect(&url)
        .await
        .unwrap();
    let store = PgSeoAnalytics::new(pool.clone());
    let search = PgSearch::new(pool.clone());
    sqlx::query("DELETE FROM flow_seo_sources WHERE origin IN ($1,$2)")
        .bind(ORIGIN)
        .bind("https://flow-index-ci-next.test")
        .execute(&pool)
        .await
        .unwrap();
    let yandex = store
        .configure(source_key(Provider::Yandex, ORIGIN))
        .await
        .unwrap();
    let (a, b) = tokio::join!(
        store.claim_index_observation(&yandex),
        store.claim_index_observation(&yandex)
    );
    let a = a.unwrap();
    let b = b.unwrap();
    assert_ne!(a.is_some(), b.is_some());
    let claim = a.or(b).unwrap();
    let restart = PgSeoAnalytics::new(pool.clone());
    assert!(restart
        .claim_index_observation(&yandex)
        .await
        .unwrap()
        .is_none());
    let wrong = IndexObservation::GoogleSample {
        generation: 1,
        revision: 0,
        selected: 1,
        indexed: 1,
        alternate: 0,
        excluded: 0,
        unknown: 0,
        skipped: 0,
    };
    assert_eq!(
        store
            .finish_index_observation(&claim, Ok(Some(wrong)))
            .await,
        Err(SeoAnalyticsError::InvalidResponse)
    );
    let good = IndexObservation::YandexHost {
        provider_day: claim.day.clone(),
        in_search: 321,
    };
    store
        .finish_index_observation(&claim, Ok(Some(good.clone())))
        .await
        .unwrap();
    assert_eq!(
        store.finish_index_observation(&claim, Ok(None)).await,
        Err(SeoAnalyticsError::Stale)
    );
    let rows = search
        .seo_index_observations(Provider::Yandex)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].observation, Some(good.clone()));
    assert_eq!(rows[0].origin, ORIGIN);
    assert_eq!(rows[0].state, "available");

    // An earlier provider sample is retained when the next day fails.
    // Time travel only in this test database, with a precise owned source.
    sqlx::query(
        "UPDATE flow_seo_index_observations SET day=day-1,
                 started_at=started_at-interval '1 day',finished_at=finished_at-interval '1 day',
                 observation=jsonb_set(observation,'{provider_day}',to_jsonb((day-1)::text))
                 WHERE source_id=$1",
    )
    .bind(yandex.id)
    .execute(&pool)
    .await
    .unwrap();
    let next = store
        .claim_index_observation(&yandex)
        .await
        .unwrap()
        .unwrap();
    store
        .finish_index_observation(&next, Err(SeoAnalyticsError::RateLimited))
        .await
        .unwrap();
    let rows = search
        .seo_index_observations(Provider::Yandex)
        .await
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].state, "error");
    assert_eq!(rows[0].last_error.as_deref(), Some("rate_limited"));
    assert!(rows[0].observation.is_none());
    assert!(matches!(
        rows[1].observation,
        Some(IndexObservation::YandexHost { in_search: 321, .. })
    ));

    let replacement = store
        .configure(source_key(
            Provider::Yandex,
            "https://flow-index-ci-next.test",
        ))
        .await
        .unwrap();
    assert!(search
        .seo_index_observations(Provider::Yandex)
        .await
        .unwrap()
        .is_empty());
    assert!(
        store
            .claim_index_observation(&replacement)
            .await
            .unwrap()
            .is_none(),
        "a property change cannot reset the daily provider budget"
    );
    assert!(matches!(
        store.claim_index_observation(&yandex).await,
        Err(SeoAnalyticsError::Stale)
    ));

    // Google has its own reservation. Expired claims are not retried.
    let google = store
        .configure(source_key(Provider::Google, ORIGIN))
        .await
        .unwrap();
    let claim = store
        .claim_index_observation(&google)
        .await
        .unwrap()
        .unwrap();
    let invalid = IndexObservation::GoogleSample {
        generation: 1,
        revision: 0,
        selected: 13,
        indexed: 13,
        alternate: 0,
        excluded: 0,
        unknown: 0,
        skipped: 0,
    };
    assert_eq!(
        store
            .finish_index_observation(&claim, Ok(Some(invalid)))
            .await,
        Err(SeoAnalyticsError::InvalidResponse)
    );
    sqlx::query(
        "UPDATE flow_seo_index_observations SET started_at=now()-interval '181 seconds'
                 WHERE source_id=$1",
    )
    .bind(google.id)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        store.finish_index_observation(&claim, Ok(None)).await,
        Err(SeoAnalyticsError::Stale)
    );
    assert!(store
        .claim_index_observation(&google)
        .await
        .unwrap()
        .is_none());
    let interrupted = search
        .seo_index_observations(Provider::Google)
        .await
        .unwrap();
    assert_eq!(interrupted[0].state, "interrupted");
    assert!(interrupted[0].observation.is_none());
    sqlx::query("DELETE FROM flow_seo_sources WHERE origin IN ($1,$2)")
        .bind(ORIGIN)
        .bind("https://flow-index-ci-next.test")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    println!("FLOW_SEO_INDEX_OBSERVATIONS_PASS");
}
