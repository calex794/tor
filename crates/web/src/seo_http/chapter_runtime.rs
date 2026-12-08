//! Managed, opt-in SEO preparation loop. Never mounts a reader or sitemap.
use super::{
    chapter_checkpoint, chapter_checkpoint::SweepOutcome, chapter_refresh::RefreshOutcome,
};
use crate::{
    free_author_publish::S3FreeAuthor,
    worker_runtime::{self, Outcome, Worker},
};
use std::{sync::Arc, time::Duration};
use tokio::{task::JoinHandle, time::Instant};
use tor_contracts::paid_delivery::VerifiedChapterSourcePort;
use tor_reading::repositories::{free_s3_ref::PgFreeS3Ref, PgReader};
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
        let mut counts = Counts::default();
        loop {
            let cycle = worker_runtime::cycle(Worker::ChapterSeo);
            let result = tokio::time::timeout(
                Duration::from_secs(45),
                async {
                    match encrypted.as_ref() {
                        Some((authority, source)) => {
                            chapter_checkpoint::advance(
                                &search,
                                &reader,
                                SeoMode::Public,
                                &origin,
                                generation,
                                (Some(&author), Some((authority, source.as_ref()))),
                            )
                            .await
                        }
                        None => {
                            chapter_checkpoint::advance_with_store(
                                &search,
                                &reader,
                                SeoMode::Public,
                                &origin,
                                generation,
                                &author,
                            )
                            .await
                        }
                    }
                },
            )
            .await;
            counts.cycles += 1;
            let (delay, mut outcome) = match result {
                Ok(Ok(SweepOutcome::Advanced(step))) => {
                    let outcome = match step.outcome {
                        RefreshOutcome::Stored => {
                            counts.stored += 1;
                            Outcome::Progress
                        }
                        RefreshOutcome::RetryNextSweep => {
                            counts.retries += 1;
                            Outcome::Retry
                        }
                        RefreshOutcome::NoCandidate => Outcome::Progress,
                    };
                    (Duration::from_secs(1), outcome)
                }
                Ok(Ok(SweepOutcome::Idle)) => (Duration::from_secs(2), Outcome::Idle),
                Ok(Ok(SweepOutcome::LeaseLost)) => {
                    counts.retries += 1;
                    (Duration::from_secs(2), Outcome::Retry)
                }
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
                    retries = counts.retries,
                    failures = counts.failures,
                    pruned = counts.pruned,
                    "chapter SEO preparation cycle totals"
                );
                counts = Counts::default();
                last_cleanup = Some(Instant::now());
            }
            cycle.finish(outcome);
            tokio::time::sleep(delay).await;
        }
    })
}
