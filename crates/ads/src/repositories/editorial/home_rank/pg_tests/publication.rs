//! Real cache publication while a detached replacement is blocked on a checkout.
use super::retention::{allow_refresh, hold_book};
use super::*;
use sqlx::postgres::PgPoolOptions;

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn home_rank_pg_readers_during_refresh_and_atomic_publication() {
    let fixture = Fixture::new().await;
    let store = PgEditorial::new_with_ranked_home(fixture.pool.clone());
    let cache = store.home_rank.as_ref().unwrap();
    // Router state clones must retain the same cache, not duplicate it.
    let clone = store.clone();
    let cloned_cache = clone.home_rank.as_ref().unwrap();
    assert!(Arc::ptr_eq(&cache.slot, &cloned_cache.slot));
    assert!(Arc::ptr_eq(&cache.refresh_gate, &cloned_cache.refresh_gate));
    cache.refresh(&fixture.pool, None);
    let mut first = published(cache).await;

    // Avoid starting the deliberately paused build just before a real
    // campaign/pacing window ends. Do not extend its authority window.
    let stamp: i64 =
        sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp())*1000000)::bigint")
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    if first.token.2.saturating_sub(stamp) < 3_000_000 {
        let remaining = first.token.2.saturating_sub(stamp).max(0);
        tokio::time::sleep(Duration::from_micros(remaining as u64 + 100_000)).await;
        allow_refresh(cache).await;
        cache.refresh(&fixture.pool, Some(first.token));
        first = published(cache).await;
    }
    let before = first.token.0;
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let blocked_pool = PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(15))
        .connect(&url)
        .await
        .unwrap();
    let checkout = blocked_pool.acquire().await.unwrap();

    allow_refresh(cache).await;
    cache.refresh(&blocked_pool, Some(first.token));
    assert!(
        cache.refresh_gate.try_lock().is_err(),
        "the detached replacement must own the singleflight permit"
    );
    {
        let state = cache.slot.try_lock().expect("state lock must remain free");
        assert!(Arc::ptr_eq(state.current.as_ref().unwrap(), &first));
        assert_eq!(state.current.as_ref().unwrap().token.0, before);
    }

    // Exercise the real optimized read path, not home_cards fallback.
    // The replacement cannot acquire its own DB connection yet.
    let warm = tokio::time::timeout(Duration::from_secs(3), neutral_rows(cache, &fixture.pool))
        .await
        .expect("valid reader must not wait for the replacement")
        .expect("valid reader must use the current generation");
    assert_eq!(warm.len(), model::MAX_CANDIDATES);
    let book = warm
        .iter()
        .map(|r| r.get::<i64, _>("book_id"))
        .find(|id| fixture.ids.binary_search(id).is_ok())
        .expect("a fixture candidate must be selected");
    assert!(cache.refresh_gate.try_lock().is_err());
    assert_eq!(
        neutral_parity(&fixture, &first, None).await.len(),
        warm.len()
    );

    // A real committed hold invalidates exactly the same Arc. Fresh
    // requests must not use it even though the state mutex is free.
    hold_book(&fixture.pool, book).await;
    assert_eq!(fixture.revision().await, before + 1);
    allow_refresh(cache).await;
    assert!(matches!(
        neutral_rows(cache, &fixture.pool).await,
        Err(EditorialError::Unavailable)
    ));
    // A second refresh with an available pool must be refused by the gate,
    // not by cooldown, old-reader retention, or an occupied state lock.
    cache.refresh(&fixture.pool, Some(first.token));
    {
        let state = cache.slot.try_lock().expect("state lock still free");
        assert!(state.next_refresh.is_none());
        assert!(Arc::ptr_eq(state.current.as_ref().unwrap(), &first));
    }
    let cards = store.home_cards(None).await.unwrap();
    assert_eq!(cards.len(), 40);
    assert!(cards.iter().all(|card| card.book_id() != book));
    assert!(cache.refresh_gate.try_lock().is_err());
    // Waiting for the blocked replacement times out without taking a state
    // lock or returning the old generation, even when it is retained.
    assert!(cache.replacement_after(first.token).await.is_none());
    assert!(cache.slot.try_lock().is_ok());

    // Let the real loader capture the new revision. Publish one complete Arc.
    drop(checkout);
    let next = published(cache).await;
    assert_eq!(next.token.0, before + 1);
    assert!(!Arc::ptr_eq(&first, &next));
    let replacement = cache.replacement_after(first.token).await.unwrap();
    assert!(Arc::ptr_eq(&replacement, &next));
    drop(replacement);
    assert!(cache.replacement_after(next.token).await.is_none());
    {
        let state = cache.slot.lock().await;
        assert!(Arc::ptr_eq(state.current.as_ref().unwrap(), &next));
        assert!(Arc::ptr_eq(&state.retired.upgrade().unwrap(), &first));
    }
    let rows = neutral_rows(cache, &fixture.pool).await.unwrap();
    assert_eq!(rows.len(), model::MAX_CANDIDATES);
    assert!(rows.iter().all(|row| row.get::<i64, _>("book_id") != book));
    assert!(neutral_parity(&fixture, &next, None)
        .await
        .iter()
        .all(|row| row.0 != book));

    // The retained generation prevents a third concurrent generation.
    allow_refresh(cache).await;
    cache.refresh(&fixture.pool, Some(next.token));
    assert!(cache.refresh_gate.try_lock().is_ok());
    assert!(cache.slot.lock().await.next_refresh.is_none());
    drop(first);
    assert!(cache.slot.lock().await.retired.upgrade().is_none());

    // Recovery can build again after the last reader releases the old Arc.
    cache.refresh(&fixture.pool, Some(next.token));
    let recovered = published(cache).await;
    assert!(!Arc::ptr_eq(&next, &recovered));
    assert_eq!(recovered.token.0, before + 1);
    drop(next);
    assert!(cache.slot.lock().await.retired.upgrade().is_none());

    // A replacement may complete while a stale reader is waiting, rather
    // than before the first slot check. Poll the actual future while the
    // gate is held, then publish an already captured real generation.
    let old_token = recovered.token;
    let changed = *fixture.ids.iter().find(|&&id| id != book).unwrap();
    hold_book(&fixture.pool, changed).await;
    let rebuilt = Arc::new(
        snapshot::refresh(&fixture.pool, Some(recovered.clone()))
            .await
            .unwrap(),
    );
    assert_ne!(rebuilt.token.0, old_token.0);
    let gate = cache.refresh_gate.lock().await;
    let mut waiter = Box::pin(cache.replacement_after(old_token));
    assert!(
        std::future::poll_fn(|cx| {
            std::task::Poll::Ready(std::future::Future::poll(waiter.as_mut(), cx).is_pending())
        })
        .await
    );
    {
        let mut state = cache.slot.lock().await;
        let old = state.current.replace(rebuilt.clone()).unwrap();
        state.retired = Arc::downgrade(&old);
    }
    drop(gate);
    let joined = waiter.await.unwrap();
    assert!(Arc::ptr_eq(&joined, &rebuilt));
    drop(joined);
    drop(recovered);
    assert!(cache.slot.lock().await.retired.upgrade().is_none());
    assert!(neutral_parity(&fixture, &rebuilt, None)
        .await
        .iter()
        .all(|row| row.0 != changed));
    blocked_pool.close().await;
    fixture.clean().await;
    println!("HOME_RANK_PUBLICATION_LIVE_READER_AND_STALE_REJECTION_PASS");
}
