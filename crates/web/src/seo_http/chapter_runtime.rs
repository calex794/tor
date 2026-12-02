//! Managed, opt-in SEO preparation loop. Never mounts a reader or sitemap.
use super::{
    chapter_checkpoint, chapter_checkpoint::SweepOutcome, chapter_refresh::RefreshOutcome,
};
use crate::free_author_publish::S3FreeAuthor;
use std::time::Duration;
use tokio::{task::JoinHandle, time::Instant};
use tor_reading::repositories::PgReader;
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
    tokio::spawn(async move {
        tracing::info!("chapter SEO preparation worker started");
        let mut last_cleanup = None::<Instant>;
        let mut counts = Counts::default();
        loop {
            let result = tokio::time::timeout(
                Duration::from_secs(45),
                chapter_checkpoint::advance_with_store(
                    &search,
                    &reader,
                    SeoMode::Public,
                    &origin,
                    generation,
                    &author,
                ),
            )
            .await;
            counts.cycles += 1;
            let delay = match result {
                Ok(Ok(SweepOutcome::Advanced(step))) => {
                    match step.outcome {
                        RefreshOutcome::Stored => counts.stored += 1,
                        RefreshOutcome::RetryNextSweep => counts.retries += 1,
                        RefreshOutcome::NoCandidate => {}
                    }
                    Duration::from_secs(1)
                }
                Ok(Ok(SweepOutcome::Idle | SweepOutcome::LeaseLost)) => Duration::from_secs(2),
                _ => {
                    counts.failures += 1;
                    Duration::from_secs(5)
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
                    _ => counts.failures += 1,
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
            tokio::time::sleep(delay).await;
        }
    })
}
