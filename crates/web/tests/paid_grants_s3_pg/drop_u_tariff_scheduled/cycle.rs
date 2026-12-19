//! A real planner and selected-source execution share one bounded cycle.
use super::*;
use tor_web::paid_author_publish::{
    ScheduledTariffPlanning, ScheduledTariffTick, ScheduledTariffTickStop, ScheduledTariffWorker,
};

pub(super) async fn fixture<'a>(
    url: &'a str,
    owner: i64,
    (store, kek): (&S3PrivateStore, &Arc<ContentKek>),
    label: &str,
) -> Fixture<'a> {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let book = scalar(
        url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:drop-u-tariff-cycle:{label}','ru','Scheduled tariff cycle','public',{owner},'basic') RETURNING id"
        ),
    );
    let reads = Arc::new(AtomicUsize::new(0));
    let failed_reads = Arc::new(AtomicUsize::new(0));
    Fixture {
        url,
        book,
        owner,
        books: PgPaidStorage::new(catalog.pool()),
        source: source(&catalog, store, kek, false, reads.clone()),
        failed: source(&catalog, store, kek, true, failed_reads.clone()),
        catalog,
        reads,
        failed_reads,
    }
}

async fn configure_future(fixture: &Fixture<'_>, session: &str) -> i64 {
    let now = scalar(
        fixture.url,
        "SELECT floor(extract(epoch FROM clock_timestamp()))::bigint",
    );
    let target = now / 60 * 60 + 600;
    let cadence = PaidOpeningCadence {
        enabled: true,
        chapters_per_slot: 1,
        interval_days: 1,
        moscow_minute: i32::try_from((target / 60 + 180).rem_euclid(1440)).unwrap(),
        configured_cap: 1,
    };
    PgAuthoring::new(fixture.catalog.pool())
        .save_paid_opening_book_settings(
            &session_token_digest(session),
            fixture.book,
            (1, 0),
            PaidOpeningWrite::Override(cadence),
        )
        .await
        .unwrap();
    target
}

pub(super) async fn verify(
    url: &str,
    (owner, session): (i64, &str),
    storage: (&S3PrivateStore, &Arc<ContentKek>),
) {
    let due = fixture(url, owner, storage, "due").await;
    let future = fixture(url, owner, storage, "future").await;
    let first = publish(&due, storage.0, storage.1, 1).await;
    let later = publish(&future, storage.0, storage.1, 1).await;
    let claim = prepare_book(url, &due.catalog, due.book, session, 1).await;
    pg(
        url,
        &format!(
            "UPDATE book_paid_free_opening_slots SET lease_expires_at=clock_timestamp()-INTERVAL '1 second'
             WHERE book_id={} AND policy_revision={} AND target_at=to_timestamp({}::double precision)",
            due.book, claim.policy_revision, claim.target_unix
        ),
    );
    let target = configure_future(&future, session).await;
    assert!(ScheduledTariffWorker::from_cursor(-1).is_err());
    let mut worker = ScheduledTariffWorker::from_cursor(due.book - 1).unwrap();
    let report = worker.run_cycle(&due.catalog, &due.source).await;
    assert_eq!(
        report.planning,
        ScheduledTariffPlanning::Page {
            scanned: 2,
            prepared: 2,
            skipped: 0,
            failed: 0,
        }
    );
    assert_eq!(
        report.execution,
        ScheduledTariffTick {
            book_id: Some(due.book),
            opened: 1,
            stop: ScheduledTariffTickStop::WorkLimit,
        }
    );
    assert_eq!(report.next_after, 0);
    due.assert_opened(&first).await;
    assert_eq!(due.counters(), "0|1|t|1|0|1");
    assert_eq!(due.reads.load(Ordering::SeqCst), 1);
    check_future(&future, &later, target, session).await;
    let mut tail = ScheduledTariffWorker::from_cursor(future.book).unwrap();
    let idle = tail.run_cycle(&due.catalog, &due.source).await;
    assert_eq!(
        idle.planning,
        ScheduledTariffPlanning::Page {
            scanned: 0,
            prepared: 0,
            skipped: 0,
            failed: 0,
        }
    );
    assert_eq!(idle.execution.stop, ScheduledTariffTickStop::NoClaim);
    assert_eq!(idle.execution.opened, 0);
    assert_eq!(idle.next_after, 0);
    assert_eq!(due.reads.load(Ordering::SeqCst), 1);
    println!("DROP_U_TARIFF_SCHEDULED_CYCLE_OK");
}

async fn check_future(
    fixture: &Fixture<'_>,
    chapter: &TariffCandidate,
    target: i64,
    session: &str,
) {
    assert_eq!(fixture.counters(), "1|0|f|0|0|1");
    assert_eq!(fixture.candidate(chapter.pinned).await, *chapter);
    assert_eq!(
        scalar(
            fixture.url,
            &format!(
                "SELECT extract(epoch FROM target_at)::bigint FROM book_paid_free_opening_slots
                 WHERE book_id={} AND target_at>clock_timestamp() AND claim_epoch=0",
                fixture.book
            ),
        ),
        target
    );
    // Retire only the disposable future occurrence after asserting it was
    // not claimed, so later unbound legacy tests cannot see this fixture.
    PgAuthoring::new(fixture.catalog.pool())
        .save_paid_opening_book_settings(
            &session_token_digest(session),
            fixture.book,
            (1, 1),
            PaidOpeningWrite::Off,
        )
        .await
        .unwrap();
    pg(
        fixture.url,
        &format!(
            "UPDATE book_paid_free_opening_slots SET policy_invalidated_at=clock_timestamp()
             WHERE book_id={} AND target_at=to_timestamp({target}::double precision)
               AND closed_at IS NULL AND policy_invalidated_at IS NULL",
            fixture.book
        ),
    );
}

/// A held oldest frontier must not starve other books in the due queue.
pub(super) async fn verify_ready_batch(
    url: &str,
    (owner, session): (i64, &str),
    storage: (&S3PrivateStore, &Arc<ContentKek>),
) {
    let held = fixture(url, owner, storage, "batch-held").await;
    let second = fixture(url, owner, storage, "batch-second").await;
    let third = fixture(url, owner, storage, "batch-third").await;
    let first = publish(&held, storage.0, storage.1, 1).await;
    let next = publish(&second, storage.0, storage.1, 1).await;
    let last = publish(&third, storage.0, storage.1, 1).await;
    for f in [&held, &second, &third] {
        prepare_book(url, &f.catalog, f.book, session, 1).await;
    }
    let id = first.pinned.chapter_id.get();
    pg(
        url,
        &format!("UPDATE chapters SET admin_hold=true WHERE id={id}"),
    );
    pg(
        url,
        &format!(
            "UPDATE book_paid_free_opening_slots
             SET lease_expires_at=statement_timestamp()-INTERVAL '1 second'
             WHERE book_id IN ({},{},{}) AND closed_at IS NULL",
            held.book, second.book, third.book
        ),
    );
    let mut worker = ScheduledTariffWorker::from_cursor(held.book - 1).unwrap();
    let batch = worker.run_ready_batch(&held.catalog, &held.source).await;
    assert_eq!(
        batch.planning,
        ScheduledTariffPlanning::Page {
            scanned: 3,
            prepared: 0,
            skipped: 3,
            failed: 0,
        }
    );
    assert!(batch
        .execution
        .iter()
        .any(|tick| tick.book_id == Some(held.book)
            && tick.stop == ScheduledTariffTickStop::Blocked(first.pinned.chapter_id)));
    assert!(batch
        .execution
        .iter()
        .any(|tick| tick.book_id == Some(second.book) && tick.opened == 1));
    assert_eq!(held.counters(), "1|0|f|0|0|1");
    assert_eq!(second.counters(), "0|1|t|1|0|1");
    assert_eq!(third.counters(), "1|0|f|0|0|1");
    second.assert_opened(&next).await;

    let batch = worker.run_ready_batch(&held.catalog, &held.source).await;
    assert!(batch
        .execution
        .iter()
        .any(|tick| tick.book_id == Some(third.book) && tick.opened == 1));
    third.assert_opened(&last).await;
    assert_eq!(held.counters(), "1|0|f|0|0|1");
    assert_eq!(held.reads.load(Ordering::SeqCst), 2);
    pg(
        url,
        &format!("UPDATE chapters SET admin_hold=false WHERE id={id}"),
    );
    assert_eq!(held.candidate(first.pinned).await, first);
    pg(
        url,
        &format!(
            "UPDATE book_paid_free_opening_slots
             SET lease_expires_at=statement_timestamp()-INTERVAL '1 second'
             WHERE book_id={} AND closed_at IS NULL",
            held.book
        ),
    );
    let batch = worker.run_ready_batch(&held.catalog, &held.source).await;
    assert!(batch
        .execution
        .iter()
        .any(|tick| tick.book_id == Some(held.book) && tick.opened == 1));
    held.assert_opened(&first).await;
    for f in [&held, &second, &third] {
        assert_eq!(f.counters(), "0|1|t|1|0|1");
    }
    assert_eq!(held.reads.load(Ordering::SeqCst), 3);
    println!("DROP_U_TARIFF_READY_BATCH_OK");
}
