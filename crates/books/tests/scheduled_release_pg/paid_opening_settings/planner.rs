//! Real settings pagination and trusted planning on disposable PostgreSQL.
use super::*;
use tor_books::repositories::postgres::{PaidOpeningPlanOutcome, PaidOpeningPlanPage};

fn outcome(page: &PaidOpeningPlanPage, id: i64) -> PaidOpeningPlanOutcome {
    page.entries
        .iter()
        .find(|entry| entry.book_id == id)
        .unwrap()
        .outcome
}

fn prepared(page: &PaidOpeningPlanPage, id: i64) -> PreparedPaidOpeningSlot {
    let PaidOpeningPlanOutcome::Prepared(slot) = outcome(page, id) else {
        panic!("expected configured occurrence for {id}");
    };
    slot
}

async fn effects(pool: &PgPool, id: i64) -> (i64, i64, i64, i64) {
    sqlx::query_as(
        "SELECT
           (SELECT count(*) FROM book_paid_opening_authorizations WHERE book_id=$1),
           (SELECT count(*) FROM book_paid_free_opening_slots WHERE book_id=$1),
           (SELECT count(*) FROM book_paid_opening_execution_caps WHERE book_id=$1),
           (SELECT count(*) FROM chapters WHERE book_id=$1)",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn fixtures(
    pool: &PgPool,
    service: &PgAuthoring,
    owner: i64,
    digest: &[u8; 32],
    cadence: PaidOpeningCadence,
) -> Vec<i64> {
    let mut ids = Vec::new();
    for index in 0..34 {
        let id = book(pool, owner).await;
        if index != 3 {
            sqlx::query("UPDATE books SET visibility='public' WHERE id=$1")
                .bind(id)
                .execute(pool)
                .await
                .unwrap();
        }
        let mode = match index {
            0 => PaidOpeningWrite::Inherit,
            1..=4 | 33 => PaidOpeningWrite::Override(cadence),
            5 => PaidOpeningWrite::Override(PaidOpeningCadence {
                configured_cap: 0,
                ..cadence
            }),
            6 => PaidOpeningWrite::Override(PaidOpeningCadence {
                enabled: false,
                ..cadence
            }),
            _ => PaidOpeningWrite::Off,
        };
        assert_eq!(
            service
                .save_paid_opening_book_settings(digest, id, (1, 0), mode)
                .await,
            Ok(1)
        );
        if index == 4 {
            sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
                .bind(id)
                .execute(pool)
                .await
                .unwrap();
        }
        ids.push(id);
    }
    ids
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn enot_opening_planner_pages_live_settings_without_spending_or_refilling() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("@127.0.0.1:5432/tor_ci"));
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    let pool = PgPool::connect(&url).await.unwrap();
    let service = PgAuthoring::new(pool.clone());
    service.probe_paid_opening_worker().await.unwrap();
    let (owner, digest) = actor(&pool).await;
    // Explicit IDs in shared CI fixtures need not advance the Book sequence.
    // Use a real sequence-generated boundary before the unconfigured book.
    let start = book(&pool, owner).await;
    let cadence = PaidOpeningCadence {
        enabled: true,
        chapters_per_slot: 2,
        interval_days: 1,
        moscow_minute: 10,
        configured_cap: 3,
    };
    assert_eq!(
        service
            .save_paid_opening_account_default(&digest, 0, cadence)
            .await,
        Ok(1)
    );
    let unset = book(&pool, owner).await;
    let ids = fixtures(&pool, &service, owner, &digest, cadence).await;
    assert!(start < unset && unset < ids[0]);
    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
    let mut locked = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM books WHERE id=$1 FOR UPDATE")
        .bind(ids[2])
        .fetch_one(&mut *locked)
        .await
        .unwrap();
    let first = service.plan_paid_opening_page(start).await.unwrap();
    assert_eq!(first.entries.len(), 32);
    assert_eq!(first.next_after, ids[31]);
    assert_eq!(
        first.entries.iter().map(|e| e.book_id).collect::<Vec<_>>(),
        ids[..32]
    );
    let inherited = prepared(&first, ids[0]);
    let custom = prepared(&first, ids[1]);
    for &id in &ids[2..32] {
        assert_eq!(outcome(&first, id), PaidOpeningPlanOutcome::Skipped);
        assert_eq!(effects(&pool, id).await, (0, 0, 0, 0));
    }
    assert_eq!(effects(&pool, unset).await, (0, 0, 0, 0));
    locked.rollback().await.unwrap();
    let last = service
        .plan_paid_opening_page(first.next_after)
        .await
        .unwrap();
    assert_eq!(last.next_after, 0);
    assert_eq!(last.entries.len(), 2);
    assert_eq!(outcome(&last, ids[32]), PaidOpeningPlanOutcome::Skipped);
    let tail = prepared(&last, ids[33]);
    assert_eq!(tail.planned_chapters, 2);
    let replay = service.plan_paid_opening_page(start).await.unwrap();
    assert_eq!(prepared(&replay, ids[0]), inherited);
    assert_eq!(prepared(&replay, ids[1]), custom);
    assert_eq!(prepared(&replay, ids[2]).planned_chapters, 2);
    for id in [ids[0], ids[1], ids[2], ids[33]] {
        assert_eq!(effects(&pool, id).await, (1, 1, 1, 0));
    }
    revise(
        &pool,
        &service,
        &digest,
        cadence,
        start,
        &ids,
        (inherited, custom),
    )
    .await;
}

async fn revise(
    pool: &PgPool,
    service: &PgAuthoring,
    digest: &[u8; 32],
    cadence: PaidOpeningCadence,
    start: i64,
    ids: &[i64],
    (inherited, custom): (PreparedPaidOpeningSlot, PreparedPaidOpeningSlot),
) {
    assert_eq!(
        service
            .save_paid_opening_account_default(
                digest,
                1,
                PaidOpeningCadence {
                    enabled: false,
                    ..cadence
                },
            )
            .await,
        Ok(2)
    );
    let disabled = service.plan_paid_opening_page(start).await.unwrap();
    assert_eq!(outcome(&disabled, ids[0]), PaidOpeningPlanOutcome::Skipped);
    assert_eq!(prepared(&disabled, ids[1]), custom);
    assert_eq!(effects(pool, ids[0]).await, (1, 1, 1, 0));
    assert_eq!(
        service
            .save_paid_opening_account_default(
                digest,
                2,
                PaidOpeningCadence {
                    configured_cap: 1,
                    ..cadence
                },
            )
            .await,
        Ok(3)
    );
    let revised = service.plan_paid_opening_page(start).await.unwrap();
    let next = prepared(&revised, ids[0]);
    assert_ne!(next.policy_revision, inherited.policy_revision);
    assert!(next.target_unix > inherited.target_unix);
    assert_eq!(next.planned_chapters, 1);
    assert_eq!(prepared(&revised, ids[1]), custom);
    assert_eq!(effects(pool, ids[0]).await, (2, 2, 1, 0));
    let state: (i32, i64, i64) = sqlx::query_as(
        "SELECT remaining_openings,
           (SELECT count(*) FROM book_paid_free_opening_slots
             WHERE book_id=$1 AND policy_invalidated_at IS NOT NULL),
           (SELECT count(*) FROM chapter_tariff_transition_receipts WHERE book_id=$1)
         FROM book_paid_opening_execution_caps WHERE book_id=$1",
    )
    .bind(ids[0])
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(state, (1, 1, 0));
    // Keep this global-queue test fixture from becoming eligible in later
    // tests. Disable through the genuine owner API, not by deleting history.
    for id in [ids[0], ids[1], ids[2], ids[33]] {
        assert_eq!(
            service
                .save_paid_opening_book_settings(digest, id, (1, 1), PaidOpeningWrite::Off)
                .await,
            Ok(2)
        );
    }
    // Off settings are also fenced by live claim. Retire only these exact
    // disposable slots for older tests that exercise the unbound claim API.
    sqlx::query(
        "UPDATE book_paid_free_opening_slots SET policy_invalidated_at=clock_timestamp()
         WHERE book_id=ANY($1) AND closed_at IS NULL AND policy_invalidated_at IS NULL",
    )
    .bind([ids[0], ids[1], ids[2], ids[33]].as_slice())
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn enot_opening_ready_planner_prefilters_replay_and_rechecks_inheritance() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("@127.0.0.1:5432/tor_ci"));
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    let pool = PgPool::connect(&url).await.unwrap();
    let service = PgAuthoring::new(pool.clone());
    let (owner, digest) = actor(&pool).await;
    let start = book(&pool, owner).await;
    let cadence = PaidOpeningCadence {
        enabled: true,
        chapters_per_slot: 2,
        interval_days: 1,
        moscow_minute: 10,
        configured_cap: 3,
    };
    assert_eq!(
        service
            .save_paid_opening_account_default(&digest, 0, cadence)
            .await,
        Ok(1)
    );
    let ids = fixtures(&pool, &service, owner, &digest, cadence).await;
    let first = service.plan_ready_paid_opening_page(start).await.unwrap();
    assert_eq!(first.entries.len(), 34);
    assert_eq!(first.next_after, 0);
    let inherited = prepared(&first, ids[0]);
    for id in [ids[1], ids[2], ids[33]] {
        assert_eq!(prepared(&first, id).planned_chapters, 2);
    }
    for &id in &ids[3..33] {
        assert_eq!(outcome(&first, id), PaidOpeningPlanOutcome::Skipped);
        assert_eq!(effects(&pool, id).await, (0, 0, 0, 0));
    }
    let replay = service.plan_ready_paid_opening_page(start).await.unwrap();
    assert!(replay
        .entries
        .iter()
        .all(|entry| entry.outcome == PaidOpeningPlanOutcome::Skipped));
    assert_eq!(
        service
            .save_paid_opening_account_default(
                &digest,
                1,
                PaidOpeningCadence {
                    configured_cap: 1,
                    ..cadence
                },
            )
            .await,
        Ok(2)
    );
    let revised = service.plan_ready_paid_opening_page(start).await.unwrap();
    let next = prepared(&revised, ids[0]);
    assert_ne!(next.policy_revision, inherited.policy_revision);
    assert_eq!(next.planned_chapters, 1);
    for id in [ids[1], ids[2], ids[33]] {
        assert_eq!(outcome(&revised, id), PaidOpeningPlanOutcome::Skipped);
        assert_eq!(effects(&pool, id).await, (1, 1, 1, 0));
    }
    retire_ready(&pool, &service, &digest, &[ids[0], ids[1], ids[2], ids[33]]).await;
}

async fn retire_ready(pool: &PgPool, service: &PgAuthoring, digest: &[u8; 32], ids: &[i64]) {
    for &id in ids {
        assert_eq!(
            service
                .save_paid_opening_book_settings(digest, id, (1, 1), PaidOpeningWrite::Off)
                .await,
            Ok(2)
        );
    }
    sqlx::query(
        "UPDATE book_paid_free_opening_slots SET policy_invalidated_at=clock_timestamp()
         WHERE book_id=ANY($1) AND closed_at IS NULL AND policy_invalidated_at IS NULL",
    )
    .bind(ids)
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn enot_opening_ready_planner_keeps_tail_after_transaction_limit() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("@127.0.0.1:5432/tor_ci"));
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    let pool = PgPool::connect(&url).await.unwrap();
    let service = PgAuthoring::new(pool.clone());
    let (owner, digest) = actor(&pool).await;
    let start = book(&pool, owner).await;
    let cadence = PaidOpeningCadence {
        enabled: true,
        chapters_per_slot: 1,
        interval_days: 1,
        moscow_minute: 10,
        configured_cap: 1,
    };
    let mut ids = Vec::new();
    for _ in 0..35 {
        let id = book(&pool, owner).await;
        sqlx::query("UPDATE books SET visibility='public' WHERE id=$1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            service
                .save_paid_opening_book_settings(
                    &digest,
                    id,
                    (1, 0),
                    PaidOpeningWrite::Override(cadence),
                )
                .await,
            Ok(1)
        );
        ids.push(id);
    }
    let first = service.plan_ready_paid_opening_page(start).await.unwrap();
    assert_eq!(first.entries.len(), 32);
    assert_eq!(first.next_after, ids[31]);
    for &id in &ids[..32] {
        assert_eq!(prepared(&first, id).planned_chapters, 1);
    }
    for &id in &ids[32..] {
        assert_eq!(effects(&pool, id).await, (0, 0, 0, 0));
    }
    let tail = service
        .plan_ready_paid_opening_page(first.next_after)
        .await
        .unwrap();
    assert_eq!(tail.entries.len(), 3);
    assert_eq!(tail.next_after, 0);
    for &id in &ids[32..] {
        assert_eq!(prepared(&tail, id).planned_chapters, 1);
    }
    let replay = service.plan_ready_paid_opening_page(start).await.unwrap();
    assert_eq!(replay.entries.len(), 35);
    assert!(replay
        .entries
        .iter()
        .all(|entry| entry.outcome == PaidOpeningPlanOutcome::Skipped));
    for &id in &ids {
        assert_eq!(effects(&pool, id).await, (1, 1, 1, 0));
    }
    retire_ready(&pool, &service, &digest, &ids).await;
}
