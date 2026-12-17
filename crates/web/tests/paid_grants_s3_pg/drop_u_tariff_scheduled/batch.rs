//! Real PG/MinIO multi-occurrence execution and shared work budget.
use super::*;

#[path = "batch_replicas.rs"]
mod replicas;
use tor_web::paid_author_publish::{
    run_verified_scheduled_tariff_batch, ScheduledTariffTick, ScheduledTariffTickStop,
};

struct Due<'a> {
    fixture: Fixture<'a>,
    claim: PaidOpeningSlotClaim,
    chapters: Vec<TariffCandidate>,
}

impl Due<'_> {
    fn expire(&self) {
        pg(
            self.fixture.url,
            &format!(
                "UPDATE book_paid_free_opening_slots
                 SET lease_expires_at=clock_timestamp()-INTERVAL '1 second'
                 WHERE book_id={} AND policy_revision={}
                   AND target_at=to_timestamp({}::double precision) AND closed_at IS NULL",
                self.fixture.book, self.claim.policy_revision, self.claim.target_unix
            ),
        );
    }

    fn tick(&self, opened: i32, stop: ScheduledTariffTickStop) -> ScheduledTariffTick {
        ScheduledTariffTick {
            book_id: Some(self.fixture.book),
            opened,
            stop,
        }
    }

    fn hold(&self, held: bool) {
        pg(
            self.fixture.url,
            &format!(
                "UPDATE chapters SET admin_hold={held} WHERE id={}",
                self.chapters[0].pinned.chapter_id.get()
            ),
        );
    }

    async fn assert_all_opened(&self) {
        for chapter in &self.chapters {
            self.fixture.assert_opened(chapter).await;
        }
        let n = self.chapters.len();
        assert_eq!(self.fixture.counters(), format!("0|{n}|t|{n}|0|{n}"));
    }
}

async fn due<'a>(
    url: &'a str,
    (owner, session): (i64, &str),
    storage: (&S3PrivateStore, &Arc<ContentKek>),
    label: &str,
    count: i32,
) -> Due<'a> {
    let fixture = cycle::fixture(url, owner, storage, label).await;
    let mut chapters = Vec::new();
    for number in 1..=count {
        chapters.push(publish(&fixture, storage.0, storage.1, number).await);
    }
    let claim = prepare_book(url, &fixture.catalog, fixture.book, session, count).await;
    Due {
        fixture,
        claim,
        chapters,
    }
}

pub(super) async fn verify(
    url: &str,
    actor: (i64, &str),
    storage: (&S3PrivateStore, &Arc<ContentKek>),
) {
    let mut jobs = Vec::new();
    for index in 0..6 {
        jobs.push(due(url, actor, storage, &format!("batch-{index}"), 1).await);
    }
    jobs[0].hold(true);
    for job in &jobs {
        job.expire();
    }
    let catalog = &jobs[0].fixture.catalog;
    let source = &jobs[0].fixture.source;
    let batch = run_verified_scheduled_tariff_batch(catalog, source).await;
    assert_eq!(batch.attempted, 4);
    assert_eq!(batch.opened(), 3);
    assert_eq!(
        batch.ticks,
        vec![
            jobs[0].tick(
                0,
                ScheduledTariffTickStop::Blocked(jobs[0].chapters[0].pinned.chapter_id),
            ),
            jobs[1].tick(1, ScheduledTariffTickStop::WorkLimit),
            jobs[2].tick(1, ScheduledTariffTickStop::WorkLimit),
            jobs[3].tick(1, ScheduledTariffTickStop::WorkLimit),
        ]
    );
    for job in &jobs[1..4] {
        job.assert_all_opened().await;
    }
    for job in [&jobs[0], &jobs[4], &jobs[5]] {
        assert_eq!(job.fixture.counters(), "1|0|f|0|0|1");
    }
    assert_eq!(jobs[0].fixture.reads.load(Ordering::SeqCst), 3);

    let failed = run_verified_scheduled_tariff_batch(catalog, &jobs[0].fixture.failed).await;
    assert_eq!(failed.attempted, 1);
    assert_eq!(failed.opened(), 0);
    assert_eq!(
        failed.ticks,
        vec![jobs[4].tick(0, ScheduledTariffTickStop::Failed(AuthorError::Unavailable))]
    );
    assert_eq!(jobs[0].fixture.failed_reads.load(Ordering::SeqCst), 1);
    assert_eq!(jobs[4].fixture.counters(), "1|0|f|0|0|1");
    assert_eq!(jobs[5].fixture.counters(), "1|0|f|0|0|1");

    jobs[0].hold(false);
    jobs[0].expire();
    jobs[4].expire();
    let recovered = run_verified_scheduled_tariff_batch(catalog, source).await;
    assert_eq!(recovered.attempted, 3);
    assert_eq!(recovered.opened(), 3);
    for job in &jobs {
        job.assert_all_opened().await;
    }
    assert_eq!(jobs[0].fixture.reads.load(Ordering::SeqCst), 6);
    Box::pin(verify_shared_steps(url, actor, storage)).await;
    println!("DROP_U_TARIFF_SCHEDULED_EXECUTION_BATCH_OK");
    Box::pin(replicas::verify(url, actor, storage)).await;
}

async fn verify_shared_steps(
    url: &str,
    actor: (i64, &str),
    storage: (&S3PrivateStore, &Arc<ContentKek>),
) {
    let first = due(url, actor, storage, "batch-steps-first", 12).await;
    let second = due(url, actor, storage, "batch-steps-second", 10).await;
    first.expire();
    second.expire();
    let catalog = &first.fixture.catalog;
    let source = &first.fixture.source;
    let batch = run_verified_scheduled_tariff_batch(catalog, source).await;
    assert_eq!(batch.attempted, 20);
    assert_eq!(batch.opened(), 20);
    assert_eq!(
        batch.ticks,
        vec![
            first.tick(12, ScheduledTariffTickStop::WorkLimit),
            second.tick(8, ScheduledTariffTickStop::WorkLimit),
        ]
    );
    first.assert_all_opened().await;
    assert_eq!(second.fixture.counters(), "2|8|f|8|0|10");
    for chapter in &second.chapters[..8] {
        second.fixture.assert_opened(chapter).await;
    }
    for chapter in &second.chapters[8..] {
        assert_eq!(second.fixture.candidate(chapter.pinned).await, *chapter);
    }
    // A real active lease prevents another claim until controlled expiry.
    let idle = run_verified_scheduled_tariff_batch(catalog, source).await;
    assert_eq!(idle.attempted, 0);
    assert_eq!(idle.ticks[0].stop, ScheduledTariffTickStop::NoClaim);
    assert_eq!(first.fixture.reads.load(Ordering::SeqCst), 20);
    second.expire();
    let resumed = run_verified_scheduled_tariff_batch(catalog, source).await;
    assert_eq!(resumed.attempted, 2);
    assert_eq!(resumed.opened(), 2);
    second.assert_all_opened().await;
    assert_eq!(first.fixture.reads.load(Ordering::SeqCst), 22);
}
