//! Trusted discovery does not grant authorization or modify chapter tariffs.
use super::{
    paid_opening_settings::{actor, book},
    *,
};
use tor_books::repositories::postgres::{PaidOpeningCadence, PaidOpeningWrite};

async fn public(pool: &PgPool, id: i64) {
    sqlx::query("UPDATE books SET visibility='public' WHERE id=$1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn drop_u_discovery_pages_and_rechecks_live_policy() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("@127.0.0.1:5432/tor_ci"));
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    let pool = PgPool::connect(&url).await.unwrap();
    let service = PgAuthoring::new(pool.clone());
    let (owner, digest) = actor(&pool).await;
    let first = book(&pool, owner).await;
    let off = book(&pool, owner).await;
    let hidden = book(&pool, owner).await;
    let unset = book(&pool, owner).await;
    let zero = book(&pool, owner).await;
    let inherited = book(&pool, owner).await;
    let cadence = PaidOpeningCadence {
        enabled: true,
        chapters_per_slot: 2,
        interval_days: 1,
        moscow_minute: 700,
        configured_cap: 3,
    };
    service
        .save_paid_opening_account_default(&digest, 0, cadence)
        .await
        .unwrap();
    for (id, mode) in [
        (first, PaidOpeningWrite::Override(cadence)),
        (off, PaidOpeningWrite::Off),
        (hidden, PaidOpeningWrite::Override(cadence)),
        (
            zero,
            PaidOpeningWrite::Override(PaidOpeningCadence {
                configured_cap: 0,
                ..cadence
            }),
        ),
        (inherited, PaidOpeningWrite::Inherit),
    ] {
        service
            .save_paid_opening_book_settings(&digest, id, (1, 0), mode)
            .await
            .unwrap();
    }
    for id in [first, off, unset, zero, inherited] {
        public(&pool, id).await;
    }
    assert_eq!(
        service
            .discover_paid_opening_books(first - 1, 1)
            .await
            .unwrap(),
        vec![first]
    );
    assert_eq!(
        service.discover_paid_opening_books(first, 1).await.unwrap(),
        vec![inherited]
    );
    assert_eq!(
        service.discover_paid_opening_books(first - 1, 33).await,
        Err(AuthorError::Invalid)
    );
    for id in [off, hidden, unset, zero] {
        assert_eq!(
            service.plan_discovered_paid_opening_book(id).await,
            Ok(None)
        );
    }

    let mut locked = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM books WHERE id=$1 FOR UPDATE")
        .bind(first)
        .fetch_one(&mut *locked)
        .await
        .unwrap();
    assert_eq!(
        service.plan_discovered_paid_opening_book(first).await,
        Ok(None)
    );
    locked.rollback().await.unwrap();

    let slot = service
        .plan_discovered_paid_opening_book(first)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(slot.book_id, first);
    assert_eq!(slot.planned_chapters, 2);
    assert_eq!(
        service.plan_discovered_paid_opening_book(first).await,
        Ok(Some(slot))
    );
    let cap: i32 = sqlx::query_scalar(
        "SELECT remaining_openings FROM book_paid_opening_execution_caps WHERE book_id=$1",
    )
    .bind(first)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(cap, 3);

    let inherited_slot = service
        .plan_discovered_paid_opening_book(inherited)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(inherited_slot.book_id, inherited);
    assert_eq!(inherited_slot.planned_chapters, 2);

    // Recheck policy after discovery, not the previously observed ID.
    service
        .save_paid_opening_book_settings(&digest, first, (1, 1), PaidOpeningWrite::Off)
        .await
        .unwrap();
    assert_eq!(
        service.plan_discovered_paid_opening_book(first).await,
        Ok(None)
    );
    service
        .save_paid_opening_account_default(
            &digest,
            1,
            PaidOpeningCadence {
                enabled: false,
                ..cadence
            },
        )
        .await
        .unwrap();
    assert_eq!(
        service.plan_discovered_paid_opening_book(inherited).await,
        Ok(None)
    );
    let candidates = service
        .discover_paid_opening_books(first - 1, 32)
        .await
        .unwrap();
    assert!(!candidates.contains(&first));
    assert!(!candidates.contains(&inherited));

    // Retire only these exact synthetic occurrences, preserving their ledgers.
    for slot in [slot, inherited_slot] {
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SELECT id FROM books WHERE id=$1 FOR UPDATE")
            .bind(slot.book_id)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        PgAuthoring::invalidate_paid_opening_slot(
            &mut tx,
            slot.book_id,
            slot.policy_revision,
            slot.target_unix,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
}
