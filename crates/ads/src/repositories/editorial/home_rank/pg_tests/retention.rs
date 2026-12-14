//! Exercise the real cache refresh task and the two-generation ownership bound.
use super::*;
use sqlx::postgres::PgPoolOptions;

pub(super) async fn published(cache: &Cache) -> Arc<Generation> {
    let _refresh = tokio::time::timeout(Duration::from_secs(10), cache.refresh_gate.lock())
        .await
        .expect("refresh completion deadline");
    let state = cache.slot.lock().await;
    state
        .current
        .as_ref()
        .expect("published generation")
        .clone()
}

// Bypass only the clock-based backoff in the test. The retention checks,
// loading, publication, and serving still use the real production code.
pub(super) async fn allow_refresh(cache: &Cache) {
    cache.slot.lock().await.next_refresh = None;
}

pub(super) async fn hold_book(pool: &PgPool, book: i64) {
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(book)
        .execute(pool)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn home_rank_pg_retention_and_failed_refresh() {
    let fixture = Fixture::new().await;
    let store = PgEditorial::new_with_ranked_home(fixture.pool.clone());
    let cache = store.home_rank.as_ref().unwrap();
    cache.refresh(&fixture.pool, None);
    let first = published(cache).await;
    let initial_revision = first.token.0;

    hold_book(&fixture.pool, fixture.ids[0]).await;
    allow_refresh(cache).await;
    cache.refresh(&fixture.pool, Some(first.token));
    let second = published(cache).await;
    assert_eq!(second.token.0, initial_revision + 1);
    assert!(!Arc::ptr_eq(&first, &second));

    // Simulate an in-flight reader retaining the first generation.
    // Even after the next invalidation the third build must not start.
    let retired = Arc::downgrade(&first);
    hold_book(&fixture.pool, fixture.ids[1]).await;
    allow_refresh(cache).await;
    assert!(matches!(
        cache.rows(&fixture.pool, None).await,
        Err(EditorialError::Unavailable)
    ));
    assert!(Arc::ptr_eq(&second, &published(cache).await));
    assert!(cache.slot.lock().await.next_refresh.is_none());

    let cards = store.home_cards(None).await.unwrap();
    assert_eq!(cards.len(), 40);
    assert!(cards
        .iter()
        .all(|card| card.book_id() != fixture.ids[0] && card.book_id() != fixture.ids[1]));
    assert!(retired.upgrade().is_some());
    drop(first);
    assert!(retired.upgrade().is_none());

    cache.refresh(&fixture.pool, Some(second.token));
    let third = published(cache).await;
    assert_eq!(third.token.0, initial_revision + 2);
    drop(second);
    assert!(cache.slot.lock().await.retired.upgrade().is_none());

    // An actual pool error during refresh must preserve the published
    // generation and leave the slot usable for subsequent recovery.
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let closed = PgPoolOptions::new().connect_lazy(&url).unwrap();
    closed.close().await;
    hold_book(&fixture.pool, fixture.ids[2]).await;
    allow_refresh(cache).await;
    cache.refresh(&closed, Some(third.token));
    assert!(Arc::ptr_eq(&third, &published(cache).await));
    assert!(cache.slot.lock().await.next_refresh.is_some());

    // Deterministically check the cooldown even on a slow CI runner.
    cache.slot.lock().await.next_refresh = Some(Instant::now() + Duration::from_secs(60));
    cache.refresh(&fixture.pool, Some(third.token));
    assert!(Arc::ptr_eq(&third, &published(cache).await));
    assert!(matches!(
        cache.rows(&fixture.pool, None).await,
        Err(EditorialError::Unavailable)
    ));
    assert!(store
        .home_cards(None)
        .await
        .unwrap()
        .iter()
        .all(|card| card.book_id() != fixture.ids[2]));

    allow_refresh(cache).await;
    cache.refresh(&fixture.pool, Some(third.token));
    let recovered = published(cache).await;
    assert_eq!(recovered.token.0, initial_revision + 3);
    drop(third);
    assert!(cache.slot.lock().await.retired.upgrade().is_none());
    let rows = parity(&fixture, &recovered, None).await;
    assert!(rows.iter().all(|row| !fixture.ids[..3].contains(&row.0)));
    fixture.clean().await;
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn home_rank_pg_refresh_survives_cancelled_request() {
    let fixture = Fixture::new().await;
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(15))
        .connect(&url)
        .await
        .unwrap();
    let checkout = pool.acquire().await.unwrap();
    let store = PgEditorial::new_with_ranked_home(pool.clone());
    let cache = store.home_rank.as_ref().unwrap().clone();
    let request = tokio::spawn(async move { store.home_cards(None).await });

    // A held checkout prevents both refresh and SQL fallback from
    // completing. Observe the actual refresh lock before cancelling.
    tokio::time::timeout(Duration::from_secs(3), async {
        while cache.refresh_gate.try_lock().is_ok() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("request must initiate refresh");
    assert!(
        cache.slot.try_lock().is_ok(),
        "cold build must not hold state"
    );
    request.abort();
    assert!(matches!(request.await, Err(error) if error.is_cancelled()));
    drop(checkout);

    let generation = published(&cache).await;
    assert_eq!(generation.token.0, fixture.revision().await);
    assert_eq!(
        cache.rows(&pool, None).await.unwrap().len(),
        model::MAX_CANDIDATES
    );
    pool.close().await;
    fixture.clean().await;
}
