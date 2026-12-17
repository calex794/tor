//! Two independent catalog pools and executors on the same real queue.
//! Pause A after its selected SINGLE read, before its durable tariff CAS.
use super::*;
use tokio::sync::Barrier;

pub(super) async fn verify(
    url: &str,
    actor: (i64, &str),
    storage: (&S3PrivateStore, &Arc<ContentKek>),
) {
    let mut jobs = Vec::new();
    for index in 0..5 {
        jobs.push(due(url, actor, storage, &format!("replicas-{index}"), 1).await);
    }
    for job in &jobs {
        job.expire();
    }
    let first = &jobs[0];
    let other = &jobs[1];
    let arrived = Arc::new(Barrier::new(2));
    let resume = Arc::new(Barrier::new(2));
    let gated = fences::fenced_source(
        &first.fixture,
        storage.0,
        storage.1,
        fences::Fence::Pause(arrived.clone(), resume.clone()),
    );

    let began = std::time::Instant::now();
    let (a, b) = tokio::time::timeout(Duration::from_secs(60), async {
        tokio::join!(
            run_verified_scheduled_tariff_batch(&first.fixture.catalog, &gated),
            async {
                // Both executors operate through independent PgCatalog pools.
                // B cannot take A's already leased occurrence while A is
                // deliberately paused after real S3 I/O.
                arrived.wait().await;
                assert_eq!(first.fixture.reads.load(Ordering::SeqCst), 1);
                assert_live_uncommitted(first).await;

                let b = run_verified_scheduled_tariff_batch(
                    &other.fixture.catalog,
                    &other.fixture.source,
                )
                .await;
                assert_eq!(b.attempted, 4);
                assert_eq!(b.opened(), 4);
                assert_eq!(
                    b.ticks,
                    jobs[1..]
                        .iter()
                        .map(|job| job.tick(1, ScheduledTariffTickStop::WorkLimit))
                        .collect::<Vec<_>>()
                );
                for job in &jobs[1..] {
                    job.assert_all_opened().await;
                }
                // Independent progress while A is paused, not merely two
                // calls that happened to execute serially.
                assert_live_uncommitted(first).await;
                resume.wait().await;
                b
            }
        )
    })
    .await
    .expect("overlapping executor witness must finish before the real lease expires");

    assert_eq!(a.attempted, 1);
    assert_eq!(a.opened(), 1);
    assert_eq!(
        a.ticks,
        vec![
            first.tick(1, ScheduledTariffTickStop::WorkLimit),
            ScheduledTariffTick {
                book_id: None,
                opened: 0,
                stop: ScheduledTariffTickStop::NoClaim,
            },
        ]
    );
    assert_eq!(a.opened() + b.opened(), 5);
    assert_eq!(first.fixture.reads.load(Ordering::SeqCst), 1);
    assert_eq!(other.fixture.reads.load(Ordering::SeqCst), 4);
    for job in &jobs {
        job.assert_all_opened().await;
        assert_eq!(
            scalar(
                url,
                &format!(
                    "SELECT claim_epoch FROM book_paid_free_opening_slots WHERE book_id={}",
                    job.fixture.book
                ),
            ),
            job.claim.claim_epoch + 1
        );
    }

    let idle =
        run_verified_scheduled_tariff_batch(&other.fixture.catalog, &other.fixture.source).await;
    assert_eq!(idle.attempted, 0);
    assert_eq!(idle.opened(), 0);
    assert_eq!(idle.ticks[0].stop, ScheduledTariffTickStop::NoClaim);
    assert_eq!(other.fixture.reads.load(Ordering::SeqCst), 4);
    println!(
        "DROP_U_EXECUTOR_REPLICAS books=5 opened_a=1 opened_b=4 reads=5 elapsed_ms={}",
        began.elapsed().as_millis()
    );
    println!("DROP_U_TARIFF_SCHEDULED_EXECUTOR_REPLICAS_OK");
}

async fn assert_live_uncommitted(job: &Due<'_>) {
    assert_eq!(job.fixture.counters(), "1|0|f|0|0|1");
    assert_eq!(
        job.fixture.candidate(job.chapters[0].pinned).await,
        job.chapters[0]
    );
    assert_eq!(
        scalar(
            job.fixture.url,
            &format!(
                "SELECT count(*) FROM book_paid_free_opening_slots
                 WHERE book_id={} AND claim_epoch={} AND closed_at IS NULL
                   AND lease_expires_at>clock_timestamp()",
                job.fixture.book,
                job.claim.claim_epoch + 1
            ),
        ),
        1
    );
}
