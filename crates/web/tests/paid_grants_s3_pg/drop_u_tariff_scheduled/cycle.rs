//! A real planner and selected-source execution share one bounded cycle.
use super::*;
use tor_web::paid_author_publish::{
    ScheduledTariffBatch, ScheduledTariffPlanning, ScheduledTariffTick, ScheduledTariffTickStop,
    ScheduledTariffWorker,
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
        ScheduledTariffBatch {
            ticks: vec![
                ScheduledTariffTick {
                    book_id: Some(due.book),
                    opened: 1,
                    stop: ScheduledTariffTickStop::WorkLimit,
                },
                ScheduledTariffTick {
                    book_id: None,
                    opened: 0,
                    stop: ScheduledTariffTickStop::NoClaim,
                },
            ],
            attempted: 1,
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
    assert_eq!(
        idle.execution,
        ScheduledTariffBatch {
            ticks: vec![ScheduledTariffTick {
                book_id: None,
                opened: 0,
                stop: ScheduledTariffTickStop::NoClaim,
            }],
            attempted: 0,
        }
    );
    assert_eq!(idle.next_after, 0);
    assert_eq!(due.reads.load(Ordering::SeqCst), 1);
    println!("DROP_U_TARIFF_SCHEDULED_CYCLE_OK");
    Box::pin(verify_burst(url, (owner, session), storage)).await;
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

async fn verify_burst(
    url: &str,
    (owner, session): (i64, &str),
    storage: (&S3PrivateStore, &Arc<ContentKek>),
) {
    let due = fixture(url, owner, storage, "burst-due").await;
    // Bulk seed only inactive test settings between two actual publications.
    // These rows must not create authorizations, caps, slots or provider I/O.
    pg(
        url,
        &format!(
            "WITH seeded AS (
                 INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id)
                 SELECT 'ci:drop-u-burst-off:' || n,'ru','Inactive burst fixture','public',{owner}
                 FROM generate_series(1,256) n RETURNING id
             )
             INSERT INTO book_paid_opening_settings
                 (book_id,owner_user_id,ownership_revision,revision,mode)
             SELECT id,{owner},1,1,'off' FROM seeded"
        ),
    );
    let future = fixture(url, owner, storage, "burst-future").await;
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
    let expected_cursor = scalar(
        url,
        "SELECT id FROM books WHERE source_identity LIKE 'ci:drop-u-burst-off:%'
         ORDER BY id OFFSET 254 LIMIT 1",
    );
    let mut worker = ScheduledTariffWorker::from_cursor(due.book - 1).unwrap();
    let first_cycle = worker.run_cycle(&due.catalog, &due.source).await;
    assert_eq!(
        first_cycle.planning,
        ScheduledTariffPlanning::Page {
            scanned: 256,
            prepared: 1,
            skipped: 255,
            failed: 0,
        }
    );
    assert_eq!(first_cycle.next_after, expected_cursor);
    assert_eq!(
        first_cycle.execution,
        ScheduledTariffBatch {
            ticks: vec![
                ScheduledTariffTick {
                    book_id: Some(due.book),
                    opened: 1,
                    stop: ScheduledTariffTickStop::WorkLimit,
                },
                ScheduledTariffTick {
                    book_id: None,
                    opened: 0,
                    stop: ScheduledTariffTickStop::NoClaim,
                },
            ],
            attempted: 1,
        }
    );
    due.assert_opened(&first).await;
    assert_eq!(due.counters(), "0|1|t|1|0|1");
    assert_eq!(
        scalar(
            url,
            &format!(
                "SELECT count(*) FROM book_paid_free_opening_slots WHERE book_id={}",
                future.book
            ),
        ),
        0
    );
    let tail = worker.run_cycle(&due.catalog, &due.source).await;
    assert_eq!(
        tail.planning,
        ScheduledTariffPlanning::Page {
            scanned: 2,
            prepared: 1,
            skipped: 1,
            failed: 0,
        }
    );
    assert_eq!(tail.next_after, 0);
    assert_eq!(
        tail.execution,
        ScheduledTariffBatch {
            ticks: vec![ScheduledTariffTick {
                book_id: None,
                opened: 0,
                stop: ScheduledTariffTickStop::NoClaim,
            }],
            attempted: 0,
        }
    );
    check_future(&future, &later, target, session).await;
    assert_eq!(due.reads.load(Ordering::SeqCst), 1);
    assert_eq!(
        scalar(
            url,
            "SELECT count(*) FROM book_paid_free_opening_slots s
             JOIN books b ON b.id=s.book_id
             WHERE b.source_identity LIKE 'ci:drop-u-burst-off:%'",
        ),
        0
    );
    println!("DROP_U_TARIFF_SCHEDULED_PLAN_BURST_OK");
}
