use super::*;

#[path = "paid_opening_settings/jitter.rs"]
mod jitter;
#[path = "paid_opening_settings/million.rs"]
mod million;
#[path = "paid_opening_settings/planner.rs"]
mod planner;
#[path = "paid_opening_settings/scale.rs"]
mod scale;
use tor_books::{
    repositories::postgres::{
        PaidOpeningCadence, PaidOpeningSlotClaim, PaidOpeningWrite, PreparedPaidOpeningSlot,
    },
    services::{paid_free_opening::OpeningCap, paid_opening_selection::EffectivePaidOpening},
};

async fn actor(pool: &PgPool) -> (i64, [u8; 32]) {
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES('enot-opening-settings-' || gen_random_uuid()::text || '@tor-ci.example',
                'Opening policy owner','$argon2id$test') RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let mut digest = [0x9a; 32];
    digest[..8].copy_from_slice(&user.to_be_bytes());
    sqlx::query(
        "INSERT INTO sessions(user_id,token_hash,expires_at)
         VALUES($1,$2,now()+interval '1 hour')",
    )
    .bind(user)
    .bind(digest.as_slice())
    .execute(pool)
    .await
    .unwrap();
    (user, digest)
}

async fn book(pool: &PgPool, actor: i64) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id)
         VALUES('ci:opening-settings:' || gen_random_uuid()::text,'ru','Opening settings','draft',$1)
         RETURNING id",
    )
    .bind(actor)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn enot_opening_settings_save_authenticated_revisions_without_work() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("@127.0.0.1:5432/tor_ci"));
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    let pool = PgPool::connect(&url).await.unwrap();
    let service = PgAuthoring::new(pool.clone());
    let (owner, digest) = actor(&pool).await;
    let (_, foreign) = actor(&pool).await;
    let inherited = book(&pool, owner).await;
    let custom = book(&pool, owner).await;
    let unset = book(&pool, owner).await;
    let default = PaidOpeningCadence {
        enabled: true,
        chapters_per_slot: 3,
        interval_days: 2,
        moscow_minute: 1430,
        configured_cap: 2,
    };
    assert_eq!(
        service
            .save_paid_opening_book_settings(&foreign, inherited, (1, 0), PaidOpeningWrite::Inherit)
            .await,
        Err(AuthorError::Missing)
    );
    assert_eq!(
        service
            .save_paid_opening_account_default(&digest, 0, default)
            .await,
        Ok(1)
    );
    assert_eq!(
        service
            .save_paid_opening_account_default(&digest, 0, default)
            .await,
        Err(AuthorError::Conflict)
    );
    assert!(service
        .owned_paid_opening_settings(&digest, unset)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        service
            .save_paid_opening_book_settings(&digest, inherited, (1, 0), PaidOpeningWrite::Inherit)
            .await,
        Ok(1)
    );
    let overwrite = PaidOpeningWrite::Override(PaidOpeningCadence {
        configured_cap: 1,
        ..default
    });
    let (left, right) = tokio::join!(
        service.save_paid_opening_book_settings(&digest, custom, (1, 0), overwrite),
        service.save_paid_opening_book_settings(&digest, custom, (1, 0), overwrite),
    );
    assert!(
        (left == Ok(1) && right == Err(AuthorError::Conflict))
            || (right == Ok(1) && left == Err(AuthorError::Conflict))
    );
    let before = service
        .owned_paid_opening_settings(&digest, inherited)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(before.budget(0, OpeningCap::Remaining(2)), 2);
    assert_eq!(
        service
            .save_paid_opening_account_default(
                &digest,
                1,
                PaidOpeningCadence {
                    enabled: false,
                    ..default
                },
            )
            .await,
        Ok(2)
    );
    let after = service
        .owned_paid_opening_settings(&digest, inherited)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.budget(0, OpeningCap::Remaining(2)), 0);
    assert_eq!(before.require_current(after), Err(AuthorError::Conflict));
    let independent = service
        .owned_paid_opening_settings(&digest, custom)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(independent.budget(0, OpeningCap::Remaining(2)), 1);

    // Draft settings do not materialize execution state or publish content.
    let books = vec![inherited, custom, unset];
    let actual: (i64, i64, i64) = sqlx::query_as(
        "SELECT
           (SELECT count(*) FROM book_paid_free_opening_slots WHERE book_id=ANY($1)),
           (SELECT count(*) FROM book_paid_opening_execution_caps WHERE book_id=ANY($1)),
           (SELECT count(*) FROM chapters WHERE book_id=ANY($1))",
    )
    .bind(&books)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(actual, (0, 0, 0));
    sqlx::query("UPDATE sessions SET revoked_at=now() WHERE token_hash=$1")
        .bind(digest.as_slice())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        service
            .save_paid_opening_book_settings(&digest, inherited, (1, 1), PaidOpeningWrite::Off)
            .await,
        Err(AuthorError::Forbidden)
    );
}

async fn wait_for_policy_row(pool: &PgPool, blocker: i32, prefix: &str) {
    tokio::time::timeout(std::time::Duration::from_secs(8), async {
        loop {
            let waiting: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM pg_stat_activity
                 WHERE state='active' AND $1=ANY(pg_blocking_pids(pid)) AND query LIKE $2)",
            )
            .bind(blocker)
            .bind(format!("{prefix}%"))
            .fetch_one(pool)
            .await
            .unwrap();
            if waiting {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        }
    })
    .await
    .expect("exact account-policy row lock must be observable");
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn enot_opening_settings_account_row_fences_inherit_but_not_override() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("@127.0.0.1:5432/tor_ci"));
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    let pool = PgPool::connect(&url).await.unwrap();
    let service = PgAuthoring::new(pool.clone());
    let (owner, digest) = actor(&pool).await;
    let inherited = book(&pool, owner).await;
    let independent = book(&pool, owner).await;
    let enabled = PaidOpeningCadence {
        enabled: true,
        chapters_per_slot: 2,
        interval_days: 3,
        moscow_minute: 10,
        configured_cap: 4,
    };
    let disabled = PaidOpeningCadence {
        enabled: false,
        ..enabled
    };
    assert_eq!(
        service
            .save_paid_opening_account_default(&digest, 0, enabled)
            .await,
        Ok(1)
    );
    for (book, mode) in [
        (inherited, PaidOpeningWrite::Inherit),
        (independent, PaidOpeningWrite::Override(enabled)),
    ] {
        assert_eq!(
            service
                .save_paid_opening_book_settings(&digest, book, (1, 0), mode)
                .await,
            Ok(1)
        );
    }
    let snapshot = service
        .owned_paid_opening_settings(&digest, inherited)
        .await
        .unwrap()
        .unwrap();
    let custom = service
        .owned_paid_opening_settings(&digest, independent)
        .await
        .unwrap()
        .unwrap();

    // Guard first: the real authenticated account save waits for the
    // transaction holding the exact inherited policy row.
    let mut locked = pool.begin().await.unwrap();
    let holder: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *locked)
        .await
        .unwrap();
    PgAuthoring::lock_current_paid_opening_settings(&mut locked, inherited, owner, snapshot)
        .await
        .unwrap();
    let (saved, ()) = tokio::join!(
        service.save_paid_opening_account_default(&digest, 1, disabled),
        async {
            wait_for_policy_row(&pool, holder, "INSERT INTO author_paid_opening_defaults").await;
            locked.commit().await.unwrap();
        }
    );
    assert_eq!(saved, Ok(2));

    // Account first: retain its row UPDATE until the fresh guard is waiting.
    // The guard must see the row's new revision after this commit, not the
    // previously prepared authorization. An override has no dependency here.
    assert_eq!(
        service
            .save_paid_opening_account_default(&digest, 2, enabled)
            .await,
        Ok(3)
    );
    let snapshot = service
        .owned_paid_opening_settings(&digest, inherited)
        .await
        .unwrap()
        .unwrap();
    let mut update = pool.begin().await.unwrap();
    let holder: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *update)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE author_paid_opening_defaults SET enabled=false,revision=revision+1
         WHERE user_id=$1 AND revision=3",
    )
    .bind(owner)
    .execute(&mut *update)
    .await
    .unwrap();
    let mut override_tx = pool.begin().await.unwrap();
    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        PgAuthoring::lock_current_paid_opening_settings(
            &mut override_tx,
            independent,
            owner,
            custom,
        ),
    )
    .await
    .expect("an override must not wait on the account row")
    .unwrap();
    override_tx.rollback().await.unwrap();
    let mut attempt = pool.begin().await.unwrap();
    let (checked, ()) = tokio::join!(
        PgAuthoring::lock_current_paid_opening_settings(&mut attempt, inherited, owner, snapshot),
        async {
            wait_for_policy_row(&pool, holder, "SELECT revision,enabled,chapters_per_slot").await;
            update.commit().await.unwrap();
        }
    );
    assert_eq!(checked, Err(AuthorError::Conflict));
    attempt.rollback().await.unwrap();
}

async fn epoch(pool: &PgPool, input: &str) -> i64 {
    sqlx::query_scalar("SELECT extract(epoch FROM $1::text::timestamptz)::bigint")
        .bind(input)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn enot_opening_authorization_keeps_moscow_anchor_across_restart() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("@127.0.0.1:5432/tor_ci"));
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    let pool = PgPool::connect(&url).await.unwrap();
    let service = PgAuthoring::new(pool.clone());
    let (owner, digest) = actor(&pool).await;
    let book = book(&pool, owner).await;
    let cadence = PaidOpeningCadence {
        enabled: true,
        chapters_per_slot: 2,
        interval_days: 3,
        moscow_minute: 10,
        configured_cap: 4,
    };
    assert_eq!(
        service
            .save_paid_opening_book_settings(
                &digest,
                book,
                (1, 0),
                PaidOpeningWrite::Override(cadence)
            )
            .await,
        Ok(1)
    );
    let snapshot = service
        .owned_paid_opening_settings(&digest, book)
        .await
        .unwrap()
        .unwrap();
    let (_, config) = snapshot.execution_source().unwrap();
    // 23:59 Moscow on Dec 6; the first eligible 00:10 is Dec 7.
    let before = epoch(&pool, "2026-12-06 20:59:00+00").await;
    let after = epoch(&pool, "2026-12-06 21:11:00+00").await;
    let first = epoch(&pool, "2026-12-06 21:10:00+00").await;
    let next = epoch(&pool, "2026-12-09 21:10:00+00").await;
    let mut tx = pool.begin().await.unwrap();
    let recorded = PgAuthoring::prepare_paid_opening_authorization_at(&mut tx, snapshot, before)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        service
            .plan_paid_free_opening_at(
                config.policy,
                recorded.anchor_day,
                before,
                config.configured_cap,
            )
            .await,
        Ok(Some(first))
    );
    let mut restarted = pool.begin().await.unwrap();
    let replayed =
        PgAuthoring::prepare_paid_opening_authorization_at(&mut restarted, snapshot, after)
            .await
            .unwrap();
    restarted.commit().await.unwrap();
    assert_eq!(recorded, replayed);
    assert_eq!(
        service
            .plan_paid_free_opening_at(
                config.policy,
                replayed.anchor_day,
                after,
                config.configured_cap,
            )
            .await,
        Ok(Some(next))
    );
    let materialized: (i64, i64, i64) = sqlx::query_as(
        "SELECT
           (SELECT count(*) FROM book_paid_opening_authorizations WHERE book_id=$1),
           (SELECT count(*) FROM book_paid_free_opening_slots WHERE book_id=$1),
           (SELECT count(*) FROM book_paid_opening_execution_caps WHERE book_id=$1)",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(materialized, (1, 0, 0));
    assert_eq!(
        service
            .save_paid_opening_book_settings(&digest, book, (1, 1), PaidOpeningWrite::Off)
            .await,
        Ok(2)
    );
    let mut stale = pool.begin().await.unwrap();
    assert_eq!(
        PgAuthoring::prepare_paid_opening_authorization_at(&mut stale, snapshot, after).await,
        Err(AuthorError::Conflict)
    );
    stale.rollback().await.unwrap();
}

async fn plan(pool: &PgPool, expected: EffectivePaidOpening, now: i64) -> PreparedPaidOpeningSlot {
    let mut tx = pool.begin().await.unwrap();
    let planned = PgAuthoring::prepare_paid_opening_due_slot_at(&mut tx, expected, now)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    planned
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn enot_opening_due_plan_preserves_overdue_occurrence_and_never_reuses_target() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("@127.0.0.1:5432/tor_ci"));
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    let pool = PgPool::connect(&url).await.unwrap();
    let service = PgAuthoring::new(pool.clone());
    let (owner, digest) = actor(&pool).await;
    let book = book(&pool, owner).await;
    let cadence = PaidOpeningCadence {
        enabled: true,
        chapters_per_slot: 2,
        interval_days: 3,
        moscow_minute: 10,
        configured_cap: 3,
    };
    assert_eq!(
        service
            .save_paid_opening_book_settings(
                &digest,
                book,
                (1, 0),
                PaidOpeningWrite::Override(cadence)
            )
            .await,
        Ok(1)
    );
    let snapshot = service
        .owned_paid_opening_settings(&digest, book)
        .await
        .unwrap()
        .unwrap();
    let before = epoch(&pool, "2026-12-06 20:59:00+00").await;
    let after = epoch(&pool, "2026-12-06 21:11:00+00").await;
    let first = epoch(&pool, "2026-12-06 21:10:00+00").await;
    let second = epoch(&pool, "2026-12-09 21:10:00+00").await;
    let third = epoch(&pool, "2026-12-12 21:10:00+00").await;
    let initial = plan(&pool, snapshot, before).await;
    assert_eq!((initial.target_unix, initial.planned_chapters), (first, 2));
    assert_eq!(plan(&pool, snapshot, after).await, initial);

    // Advance only this test's exact ledger to a completed two-chapter
    // occurrence. Live pointer/cap atomicity is a separate real MinIO test.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM books WHERE id=$1 FOR UPDATE")
        .bind(book)
        .execute(&mut *tx)
        .await
        .unwrap();
    let updated = sqlx::query(
        "UPDATE book_paid_free_opening_slots SET verified_chapters=planned_chapters,
             closed_at=target_at,claim_epoch=1
         WHERE book_id=$1 AND policy_revision=$2 AND target_at=to_timestamp($3::bigint::double precision)",
    )
    .bind(book)
    .bind(initial.policy_revision)
    .bind(first)
    .execute(&mut *tx)
    .await
    .unwrap();
    assert_eq!(updated.rows_affected(), 1);
    sqlx::query(
        "UPDATE book_paid_opening_execution_caps SET remaining_openings=1 WHERE book_id=$1",
    )
    .bind(book)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let smaller = plan(&pool, snapshot, after).await;
    assert_eq!((smaller.target_unix, smaller.planned_chapters), (second, 1));
    assert_eq!(smaller.policy_revision, initial.policy_revision);

    // Same cadence in a new revision may no longer adopt either old target.
    assert_eq!(
        service
            .save_paid_opening_book_settings(
                &digest,
                book,
                (1, 1),
                PaidOpeningWrite::Override(PaidOpeningCadence {
                    configured_cap: 6,
                    ..cadence
                })
            )
            .await,
        Ok(2)
    );
    let revised = service
        .owned_paid_opening_settings(&digest, book)
        .await
        .unwrap()
        .unwrap();
    let scheduled = plan(&pool, revised, before).await;
    assert_ne!(scheduled.policy_revision, initial.policy_revision);
    assert_eq!(
        (scheduled.target_unix, scheduled.planned_chapters),
        (third, 1)
    );

    let audit: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT count(*),count(DISTINCT target_at),
                count(*) FILTER(WHERE policy_invalidated_at IS NOT NULL),
                count(*) FILTER(WHERE closed_at IS NOT NULL)
         FROM book_paid_free_opening_slots WHERE book_id=$1",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audit, (3, 3, 1, 1));

    // The final synthetic occurrence must not become eligible for a later
    // test's global claim as the real wall clock passes its target.
    // Retire only this fixture, preserving its historical ledger.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM books WHERE id=$1 FOR UPDATE")
        .bind(book)
        .execute(&mut *tx)
        .await
        .unwrap();
    assert!(PgAuthoring::invalidate_paid_opening_slot(
        &mut tx,
        book,
        scheduled.policy_revision,
        scheduled.target_unix,
    )
    .await
    .unwrap());
    tx.commit().await.unwrap();
    let remaining: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM book_paid_free_opening_slots
         WHERE book_id=$1 AND closed_at IS NULL AND policy_invalidated_at IS NULL",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(remaining, 0);
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn enot_opening_closes_proven_empty_without_spending_or_skipping_paid_draft() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("@127.0.0.1:5432/tor_ci"));
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    let pool = PgPool::connect(&url).await.unwrap();
    let service = PgAuthoring::new(pool.clone());
    let (owner, digest) = actor(&pool).await;
    let book = book(&pool, owner).await;
    let target: i64 =
        sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp())/60)::bigint*60-60")
            .fetch_one(&pool)
            .await
            .unwrap();
    let cadence = PaidOpeningCadence {
        enabled: true,
        chapters_per_slot: 2,
        interval_days: 1,
        moscow_minute: i32::try_from((target / 60 + 180).rem_euclid(1440)).unwrap(),
        configured_cap: 3,
    };
    assert_eq!(
        service
            .save_paid_opening_book_settings(
                &digest,
                book,
                (1, 0),
                PaidOpeningWrite::Override(cadence)
            )
            .await,
        Ok(1)
    );
    let snapshot = service
        .owned_paid_opening_settings(&digest, book)
        .await
        .unwrap()
        .unwrap();
    let scheduled = plan(&pool, snapshot, target).await;
    assert_eq!(scheduled.target_unix, target);
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM books WHERE id=$1 FOR UPDATE")
        .bind(book)
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query(
            "UPDATE book_paid_free_opening_slots
             SET claim_epoch=1,lease_expires_at=clock_timestamp()+interval '2 minutes'
             WHERE book_id=$1 AND policy_revision=$2"
        )
        .bind(book)
        .bind(scheduled.policy_revision)
        .execute(&mut *tx)
        .await
        .unwrap()
        .rows_affected(),
        1
    );
    tx.commit().await.unwrap();
    let claim = PaidOpeningSlotClaim {
        book_id: book,
        policy_revision: scheduled.policy_revision,
        target_unix: target,
        claim_epoch: 1,
        planned_chapters: 2,
        verified_chapters: 0,
        max_work: 2,
    };
    let mut blocked = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM books WHERE id=$1 FOR UPDATE")
        .bind(book)
        .execute(&mut *blocked)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO chapters
             (book_id,chapter_no,title,visibility,access_level,price_amount,edit_revision)
         VALUES ($1,1,'Reserved paid draft','draft','paid',149,1)",
    )
    .bind(book)
    .execute(&mut *blocked)
    .await
    .unwrap();
    assert_eq!(
        PgAuthoring::close_bound_paid_opening_if_no_paid_chapters(&mut blocked, &claim).await,
        Ok(false)
    );
    blocked.rollback().await.unwrap();

    let mut accepted = pool.begin().await.unwrap();
    assert_eq!(
        PgAuthoring::close_bound_paid_opening_if_no_paid_chapters(&mut accepted, &claim).await,
        Ok(true)
    );
    accepted.commit().await.unwrap();
    let mut retry = pool.begin().await.unwrap();
    assert_eq!(
        PgAuthoring::close_bound_paid_opening_if_no_paid_chapters(&mut retry, &claim).await,
        Err(AuthorError::Conflict)
    );
    retry.rollback().await.unwrap();
    let after: (bool, i32, i32, i64) = sqlx::query_as(
        "SELECT s.closed_at IS NOT NULL,s.verified_chapters,cap.remaining_openings,
           (SELECT count(*) FROM book_paid_opening_transition_receipts WHERE book_id=s.book_id)
         FROM book_paid_free_opening_slots s
         JOIN book_paid_opening_execution_caps cap USING(book_id,policy_revision)
         WHERE s.book_id=$1",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(after, (true, 0, 3, 0));
    let next = plan(&pool, snapshot, target + 1).await;
    assert_eq!(next.target_unix, target + 86_400);
    assert_eq!(next.policy_revision, scheduled.policy_revision);
    assert_eq!(next.planned_chapters, 2);
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn enot_opening_creation_is_atomic_with_exact_command_replay() {
    use tor_books::services::authoring::new_book;
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("@127.0.0.1:5432/tor_ci"));
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    let pool = PgPool::connect(&url).await.unwrap();
    let service = PgAuthoring::new(pool.clone());
    let (owner, digest) = actor(&pool).await;
    let (_, foreign) = actor(&pool).await;
    sqlx::query("UPDATE users SET can_create_books=true WHERE id=$1")
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();
    let command = new_book(
        &format!("ci:opening-create:{owner}"),
        "ru",
        &format!("Opening create {owner}"),
        &"x".repeat(43),
    )
    .unwrap();
    let cadence = PaidOpeningCadence {
        enabled: true,
        chapters_per_slot: 3,
        interval_days: 2,
        moscow_minute: 1430,
        configured_cap: 5,
    };
    let choice = PaidOpeningWrite::Override(cadence);
    assert_eq!(
        service
            .create_owned_book_with_opening_settings(owner, &foreign, &command, None, None, choice)
            .await,
        Err(AuthorError::Forbidden)
    );
    // Missing reviewed delayed template fails after the Book insert. Its
    // command, Book, discount and opening configuration must all roll back.
    assert!(service
        .create_owned_book_with_opening_settings(
            owner,
            &digest,
            &command,
            Some((1, false)),
            Some(25),
            choice,
        )
        .await
        .is_err());
    let before: i64 = sqlx::query_scalar("SELECT count(*) FROM books WHERE source_identity=$1")
        .bind(&command.source_identity)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(before, 0);
    let (a, b) = tokio::join!(
        service.create_owned_book_with_opening_settings(
            owner,
            &digest,
            &command,
            None,
            Some(25),
            choice,
        ),
        service.create_owned_book_with_opening_settings(
            owner,
            &digest,
            &command,
            None,
            Some(25),
            choice,
        ),
    );
    let id = a.unwrap();
    assert_eq!(b, Ok(id));
    let view = service.owned_paid_opening_form(&digest, id).await.unwrap();
    assert_eq!(view.selection, choice);
    assert_eq!((view.ownership_revision, view.revision), (1, 1));
    assert_eq!(
        service
            .create_owned_book_with_opening_settings(
                owner,
                &digest,
                &command,
                None,
                Some(25),
                PaidOpeningWrite::Inherit,
            )
            .await,
        Err(AuthorError::Conflict)
    );
    let effects: (String, i16, i64, i64, i64) = sqlx::query_as(
        "SELECT visibility,batch_discount_override_percent,
            (SELECT count(*) FROM book_paid_free_opening_slots WHERE book_id=$1),
            (SELECT count(*) FROM book_paid_opening_execution_caps WHERE book_id=$1),
            (SELECT count(*) FROM chapters WHERE book_id=$1)
         FROM books WHERE id=$1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(effects, ("draft".to_owned(), 25, 0, 0, 0));
    let inherited = new_book(
        &format!("ci:opening-inherit:{owner}"),
        "ru",
        &format!("Opening inherit {owner}"),
        &"y".repeat(43),
    )
    .unwrap();
    let inherited = service
        .create_owned_book_with_opening_settings(
            owner,
            &digest,
            &inherited,
            None,
            None,
            PaidOpeningWrite::Inherit,
        )
        .await
        .unwrap();
    let view = service
        .owned_paid_opening_form(&digest, inherited)
        .await
        .unwrap();
    assert_eq!(view.selection, PaidOpeningWrite::Inherit);
    assert!(view.inherited.is_none());
    service
        .save_paid_opening_account_default(&digest, 0, cadence)
        .await
        .unwrap();
    let view = service
        .owned_paid_opening_form(&digest, inherited)
        .await
        .unwrap();
    assert_eq!(view.inherited, Some(cadence));
}
