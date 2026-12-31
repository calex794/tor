//! Managed, opt-in SEO preparation loop. Never mounts a reader or sitemap.
use super::chapter_batch;
use crate::{
    free_author_publish::S3FreeAuthor,
    worker_runtime::{self, Outcome, Worker},
};
use std::{sync::Arc, time::Duration};
use tokio::{task::JoinHandle, time::Instant};
use tor_contracts::paid_delivery::VerifiedChapterSourcePort;
use tor_reading::{
    repositories::{free_s3_ref::PgFreeS3Ref, PgReader},
    services::paid_delivery::CurrentEncryptedFreePort,
};
use tor_search::{
    domain::{seo::SeoMode, seo_urls::TrustedSeoOrigin},
    PgSearch,
};

#[derive(Default)]
struct Counts {
    cycles: u64,
    stored: u64,
    retries: u64,
    failures: u64,
    pruned: u64,
    publications: u64,
    throttled: u64,
    accelerated: u64,
}

/// A cancelled task leaves its durable lease to expire. No connection is
/// retained across provider I/O or the sleep between cycles.
pub fn start(
    search: PgSearch,
    reader: PgReader,
    author: S3FreeAuthor,
    origin: TrustedSeoOrigin,
    generation: i64,
) -> JoinHandle<()> {
    start_inner(search, reader, author, origin, generation, None)
}

/// Explicit opt-in; production startup still selects the existing runner.
pub fn start_with_encrypted(
    search: PgSearch,
    reader: PgReader,
    author: S3FreeAuthor,
    origin: TrustedSeoOrigin,
    generation: i64,
    encrypted: (PgFreeS3Ref, Arc<dyn VerifiedChapterSourcePort>),
) -> JoinHandle<()> {
    start_inner(search, reader, author, origin, generation, Some(encrypted))
}

fn start_inner(
    search: PgSearch,
    reader: PgReader,
    author: S3FreeAuthor,
    origin: TrustedSeoOrigin,
    generation: i64,
    encrypted: Option<(PgFreeS3Ref, Arc<dyn VerifiedChapterSourcePort>)>,
) -> JoinHandle<()> {
    worker_runtime::started(Worker::ChapterSeo);
    tokio::spawn(async move {
        tracing::info!("chapter SEO preparation worker started");
        let mut last_cleanup = None::<Instant>;
        let mut last_indexnow_repair = None::<Instant>;
        let mut repair_lane = 0;
        let mut counts = Counts::default();
        loop {
            let cycle = worker_runtime::cycle(Worker::ChapterSeo);
            let source = encrypted.as_ref().map(|(authority, source)| {
                (authority as &dyn CurrentEncryptedFreePort, source.as_ref())
            });
            let result = tokio::time::timeout(
                Duration::from_secs(45),
                chapter_batch::advance(
                    &search,
                    &reader,
                    SeoMode::Public,
                    &origin,
                    generation,
                    (Some(&author), source),
                ),
            )
            .await;
            counts.cycles += 1;
            let (delay, mut outcome) = match result {
                Ok(Ok(Some(batch))) => {
                    counts.stored += batch.stored;
                    counts.publications += batch.publications;
                    counts.retries += batch.retries + u64::from(batch.lease_lost);
                    counts.throttled += u64::from(batch.throttled);
                    if batch.lease_lost {
                        (Duration::from_secs(2), Outcome::Retry)
                    } else if batch.retries > 0 {
                        (batch.next_delay, Outcome::Retry)
                    } else {
                        counts.accelerated += u64::from(batch.next_delay < Duration::from_secs(1));
                        (batch.next_delay, Outcome::Progress)
                    }
                }
                Ok(Ok(None)) => (Duration::from_secs(2), Outcome::Idle),
                Ok(Err(_)) => {
                    counts.failures += 1;
                    (Duration::from_secs(5), Outcome::Failure)
                }
                Err(_) => {
                    counts.failures += 1;
                    (Duration::from_secs(5), Outcome::Timeout)
                }
            };
            if last_cleanup.is_none_or(|at| at.elapsed() >= Duration::from_secs(60)) {
                match tokio::time::timeout(
                    Duration::from_secs(4),
                    search.prune_expired_seo_evidence(),
                )
                .await
                {
                    Ok(Ok(removed)) => counts.pruned += removed,
                    Ok(Err(_)) => {
                        counts.failures += 1;
                        if outcome != Outcome::Timeout {
                            outcome = Outcome::Failure;
                        }
                    }
                    Err(_) => {
                        counts.failures += 1;
                        outcome = Outcome::Timeout;
                    }
                }
                tracing::info!(
                    cycles = counts.cycles,
                    stored = counts.stored,
                    publications = counts.publications,
                    throttled = counts.throttled,
                    accelerated = counts.accelerated,
                    retries = counts.retries,
                    failures = counts.failures,
                    pruned = counts.pruned,
                    "chapter SEO preparation cycle totals"
                );
                counts = Counts::default();
                last_cleanup = Some(Instant::now());
            }
            // A bounded metadata-only repair pass uses the existing task,
            // not a second SEO crawler. Leave interactive traffic priority.
            if super::indexnow_projection::requested()
                && last_indexnow_repair.is_none_or(|at| at.elapsed() >= Duration::from_secs(5))
                && search.seo_sweep_has_capacity()
                && !super::reader_activity::READERS.concurrent()
            {
                last_indexnow_repair = Some(Instant::now());
                if !matches!(
                    tokio::time::timeout(
                        Duration::from_secs(4),
                        super::indexnow_projection::reconcile(&search, generation, repair_lane),
                    )
                    .await,
                    Ok(Ok(()))
                ) {
                    tracing::warn!("IndexNow repair deferred");
                }
                repair_lane = (repair_lane + 1) % 3;
            }
            cycle.finish(outcome);
            tokio::time::sleep(delay).await;
        }
    })
}
