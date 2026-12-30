//! Both real workers use jitter for initial admission during HTTP reader load.
use super::*;
use std::time::Instant;

async fn fixture_with_offset<'a>(
    stable: &Fixture<'a>,
    storage: (&S3PrivateStore, &Arc<ContentKek>),
    domain: &str,
) -> (Fixture<'a>, i64) {
    for index in 0..32 {
        let fixture = super::super::cycle::fixture(
            stable.url,
            stable.owner,
            storage,
            &format!("jitter-{domain}-{index}"),
        )
        .await;
        let offset = scalar(
            stable.url,
            &format!(
                "SELECT tor_schedule_jitter_seconds({},'{domain}')",
                fixture.book
            ),
        );
        if offset >= 180 {
            return (fixture, offset);
        }
    }
    panic!("expected a nontrivial dispatch offset");
}

fn nominal(now: i64, offset: i64) -> i64 {
    // A real nominal minute already due, with dispatch 75..134s away.
    let target = (now + 75 - offset + 59).div_euclid(60) * 60;
    assert!(target < now);
    target
}

async fn prepare_paid(fixture: &Fixture<'_>, session: &str, target: i64) {
    let author = PgAuthoring::new(fixture.catalog.pool());
    let digest = session_token_digest(session);
    let cadence = PaidOpeningCadence {
        enabled: true,
        chapters_per_slot: 1,
        interval_days: 1,
        moscow_minute: i32::try_from((target / 60 + 180).rem_euclid(1440)).unwrap(),
        configured_cap: 1,
    };
    author
        .save_paid_opening_book_settings(
            &digest,
            fixture.book,
            (1, 0),
            PaidOpeningWrite::Override(cadence),
        )
        .await
        .unwrap();
    let view = author
        .owned_paid_opening_settings(&digest, fixture.book)
        .await
        .unwrap()
        .unwrap();
    let mut tx = fixture.catalog.pool().begin().await.unwrap();
    let planned = PgAuthoring::prepare_paid_opening_due_slot_at(&mut tx, view, target)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(planned.target_unix, target);
    tx.commit().await.unwrap();
    assert_eq!(fixture.counters(), "1|0|f|0|0|1");
    assert_eq!(
        scalar(
            fixture.url,
            &format!(
                "SELECT count(*) FROM book_paid_free_opening_slots
                 WHERE book_id={} AND claim_epoch=0 AND lease_expires_at IS NULL",
                fixture.book
            ),
        ),
        1
    );
}

async fn prepare_delayed(fixture: &Fixture<'_>, target: i64) {
    let minute = (target / 60 + 180).rem_euclid(1440);
    let time = format!("{:02}:{:02}", minute / 60, minute % 60);
    PgAuthoring::new(fixture.catalog.pool())
        .replace_book_delayed_schedule(fixture.owner, fixture.book, true, 1, &[time])
        .await
        .unwrap();
    // Only the disposable fixture's nominal cursor is positioned in the
    // current test window. Neither worker's lease or dispatch is changed.
    pg(
        fixture.url,
        &format!(
            "UPDATE book_delayed_publication_settings
             SET anchor_date=(to_timestamp({target}) AT TIME ZONE 'Europe/Moscow')::date,
                 next_slot_at=to_timestamp({target}),next_slot_index=0 WHERE book_id={}",
            fixture.book
        ),
    );
}

pub(super) async fn verify(
    stable: &Fixture<'_>,
    session: &str,
    storage: (&S3PrivateStore, &Arc<ContentKek>),
    candidates: [&TariffCandidate; 2],
) {
    let (paid, paid_offset) = fixture_with_offset(stable, storage, "drop-u-v1").await;
    let (delayed, delayed_offset) = fixture_with_offset(stable, storage, "s058-v1").await;
    let candidate = publish(&paid, storage.0, storage.1, 1).await;
    let request = save_chapter(SaveChapterRequest {
        book_id: delayed.book as u64,
        chapter_id: None,
        number: 1,
        expected_revision: 0,
        title: "Runtime jitter witness",
        body: "Exact delayed chapter body",
        access: "free",
        price_amount: 0,
        command_key: &generate_session_token(),
    })
    .unwrap();
    PgAuthoring::new(delayed.catalog.pool())
        .create_pending_free_chapter(delayed.owner, &request)
        .await
        .unwrap();
    let now = scalar(
        stable.url,
        "SELECT floor(extract(epoch FROM clock_timestamp()))::bigint",
    );
    let paid_target = nominal(now, paid_offset);
    let delayed_target = nominal(now, delayed_offset);
    let paid_dispatch = paid_target + paid_offset;
    let delayed_dispatch = delayed_target + delayed_offset;
    prepare_paid(&paid, session, paid_target).await;
    prepare_delayed(&delayed, delayed_target).await;

    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let (mut cmd, origin) = command(stable.url, true);
    // The managed runtime must apply jitter without a separate selector.
    cmd.env("TOR_SCHEDULED_RELEASE_WORKER_ENABLED", "1");
    let mut process = start(cmd, &origin, &http).await;
    let ready_now = scalar(
        stable.url,
        "SELECT floor(extract(epoch FROM clock_timestamp()))::bigint",
    );
    assert!(paid_dispatch.min(delayed_dispatch) - ready_now >= 15);
    let ids = candidates.map(|item| item.pinned.chapter_id.get());
    let deadline = Instant::now() + Duration::from_secs(180);
    let completed = Arc::new(AtomicUsize::new(0));
    let mut readers = tokio::task::JoinSet::new();
    for reader in 0..16 {
        readers.spawn(scale::reads(
            http.clone(),
            origin.clone(),
            ids,
            deadline,
            completed.clone(),
            reader,
        ));
    }
    let mut early_paid = 0;
    let mut early_delayed = 0;
    tokio::time::timeout(Duration::from_secs(165), async {
        loop {
            process.alive();
            let stamp = scalar(
                stable.url,
                "SELECT floor(extract(epoch FROM clock_timestamp()))::bigint",
            );
            if stamp < paid_dispatch - 2 {
                assert_eq!(
                    scalar(
                        stable.url,
                        &format!(
                            "SELECT count(*) FROM book_paid_free_opening_slots
                             WHERE book_id={} AND claim_epoch<>0",
                            paid.book
                        ),
                    ),
                    0
                );
                early_paid += 1;
            }
            if stamp < delayed_dispatch - 2 {
                assert_eq!(
                    scalar(
                        stable.url,
                        &format!(
                            "SELECT count(*) FROM book_delayed_publication_occurrences
                             WHERE book_id={}",
                            delayed.book
                        ),
                    ),
                    0
                );
                early_delayed += 1;
            }
            let released = scalar(
                stable.url,
                &format!(
                    "SELECT count(*) FROM chapter_publications p
                     JOIN chapters c ON c.id=p.chapter_id WHERE c.book_id={}",
                    delayed.book
                ),
            );
            if paid.counters() == "0|1|t|1|0|1" && released == 1 {
                assert!(completed.load(Ordering::SeqCst) >= 16);
                break;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    })
    .await
    .expect("both real jitter workers must complete");
    assert!(early_paid >= 5 && early_delayed >= 5);
    paid.assert_opened(&candidate).await;
    assert_eq!(
        scalar(
            stable.url,
            &format!(
                "SELECT count(*) FROM chapter_tariff_transition_receipts
                 WHERE book_id={} AND claim_epoch=1
                   AND recorded_at>=to_timestamp({paid_dispatch})",
                paid.book
            ),
        ),
        1
    );
    assert_eq!(
        scalar(
            stable.url,
            &format!(
                "SELECT count(*) FROM book_delayed_publication_occurrences
                 WHERE book_id={} AND status='completed' AND attempt_count=1
                   AND target_at=to_timestamp({delayed_target})
                   AND completed_at>=to_timestamp({delayed_dispatch})",
                delayed.book
            ),
        ),
        1
    );
    assert_eq!(
        scalar(
            stable.url,
            &format!(
                "SELECT extract(epoch FROM next_slot_at)::bigint
                 FROM book_delayed_publication_settings WHERE book_id={}",
                delayed.book
            ),
        ),
        delayed_target + 86_400
    );
    let mut requests = 0;
    while let Some(joined) = readers.join_next().await {
        requests += joined.unwrap().len();
    }
    assert_eq!(requests, completed.load(Ordering::SeqCst));
    // The 16 readers already fill the source route's 16 permits. Verify
    // the newly opened text after all readers finish, not as a 17th request.
    assert_body(&http, &origin, &candidate).await;
    process.stop().await;
    println!(
        "DROP_U_SCHEDULE_JITTER_RUNTIME_OK paid_offset={paid_offset} delayed_offset={delayed_offset} early_paid={early_paid} early_delayed={early_delayed} reader_requests={requests}"
    );
}
