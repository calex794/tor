//! F-13: recent committed editions alongside the regular repair sweep.
//! One lease, sequential verification and a shared time budget. No new
//! reader permissions, remote concurrency, source storage or fanout writes.
use super::chapter_refresh::{refresh, RefreshOutcome, RefreshSources};
use super::reader_activity::READERS;
use std::time::Duration;
use tokio::time::{timeout, Instant};
use tor_reading::repositories::PgReader;
use tor_search::{
    domain::{seo::SeoMode, seo_urls::TrustedSeoOrigin},
    repositories::seo_chapter_checkpoint::SeoSweepPace,
    repositories::seo_chapter_evidence::SeoEvidenceWindow,
    PgSearch, SearchError,
};

#[derive(Default, Debug)]
pub struct ChapterBatch {
    pub stored: u64,
    pub retries: u64,
    pub publications: u64,
    pub sweep_steps: usize,
    pub lease_lost: bool,
    pub next_delay: Duration,
    pub throttled: bool,
}

impl ChapterBatch {
    fn record(&mut self, outcome: RefreshOutcome) {
        match outcome {
            RefreshOutcome::Stored => self.stored += 1,
            RefreshOutcome::RetryNextSweep => self.retries += 1,
            RefreshOutcome::NoCandidate => {}
        }
    }
}

pub async fn advance_pg(
    search: &PgSearch,
    reader: &PgReader,
    mode: SeoMode,
    origin: &TrustedSeoOrigin,
    generation: i64,
) -> Result<Option<ChapterBatch>, SearchError> {
    advance(search, reader, mode, origin, generation, (None, None)).await
}

/// Same leased batch as the managed PACK worker, without spawning a scheduler.
#[cfg(feature = "s3-free")]
pub async fn advance_pack(
    search: &PgSearch,
    reader: &PgReader,
    origin: &TrustedSeoOrigin,
    generation: i64,
    author: &crate::free_author_publish::S3FreeAuthor,
) -> Result<Option<ChapterBatch>, SearchError> {
    advance(
        search,
        reader,
        SeoMode::Public,
        origin,
        generation,
        (Some(author), None),
    )
    .await
}

pub(super) async fn advance(
    search: &PgSearch,
    reader: &PgReader,
    mode: SeoMode,
    origin: &TrustedSeoOrigin,
    generation: i64,
    sources: RefreshSources<'_>,
) -> Result<Option<ChapterBatch>, SearchError> {
    if mode != SeoMode::Public {
        return Err(SearchError::Invalid);
    }
    let started = Instant::now();
    let throttled = !search.seo_sweep_has_capacity() || READERS.concurrent();
    let budget = Duration::from_secs(4);
    let Some(lease) = timeout(budget, search.claim_seo_sweep(generation))
        .await
        .map_err(|_| SearchError::Unavailable)??
    else {
        return Ok(None);
    };
    let mut batch = ChapterBatch {
        throttled,
        ..ChapterBatch::default()
    };
    let mut window = lease.window();
    // Always advance one repair step, even during a flood of new releases.
    let first = refresh(search, reader, mode, origin, window, sources).await?;
    batch.record(first.outcome);
    batch.sweep_steps = 1;
    let mut scan = first.scan;
    let extra = Instant::now() + Duration::from_secs(6);
    let mut recent = None;
    let mut pending = true;
    let limit = if throttled { 1 } else { 4 };
    // Keep a slow or unavailable outbox from blocking cursor settlement.
    if let Ok(Ok(events)) = timeout(budget, search.seo_publications(lease)).await {
        // Under contention keep both lanes moving, but take only one
        // publication and one sweep step. Resume other hints next cycle.
        pending = events.len() >= 4 || events.len() > limit;
        for event in events.into_iter().take(limit) {
            if let Some(id) = event.chapter_id() {
                let exact = SeoEvidenceWindow {
                    render_generation: generation,
                    after: id - 1,
                    through: id,
                };
                let attempt = refresh(search, reader, mode, origin, exact, sources);
                match tokio::time::timeout_at(extra, attempt).await {
                    Ok(Ok(step)) => batch.record(step.outcome),
                    _ => {
                        pending = true;
                        batch.retries += 1;
                        break;
                    }
                }
                // Independent notification projection, under the same time
                // budget. Failure never delays reader access or consumes a
                // notification; the durable repair pass revisits missed hints.
                if super::indexnow_projection::requested()
                    && Instant::now() < extra
                    && !matches!(
                        tokio::time::timeout_at(
                            extra,
                            super::indexnow_projection::publication_hint(search, generation, id),
                        )
                        .await,
                        Ok(Ok(()))
                    )
                {
                    tracing::warn!("chapter IndexNow publication hint deferred");
                }
            }
            batch.publications += 1;
            recent = Some(event);
        }
    } else {
        batch.retries += 1;
    }
    if let Some(last) = recent
        && !timeout(budget, search.settle_seo_publications(lease, &last))
            .await
            .map_err(|_| SearchError::Unavailable)??
    {
        batch.lease_lost = true;
        return Ok(Some(batch));
    }
    // A cold catalog can advance up to four chapters per pause. Do not
    // skip a failed lookup or cross the fixed high-water mark.
    while batch.sweep_steps < limit && scan.next_after < window.through && Instant::now() < extra {
        window.after = scan.next_after;
        let attempt = refresh(search, reader, mode, origin, window, sources);
        match tokio::time::timeout_at(extra, attempt).await {
            Ok(Ok(step)) => {
                batch.record(step.outcome);
                batch.sweep_steps += 1;
                scan = step.scan;
            }
            _ => {
                batch.retries += 1;
                break;
            }
        }
    }
    let pace = if batch.retries > 0 {
        SeoSweepPace::Retry
    } else if throttled || batch.stored == 0 {
        SeoSweepPace::Regular
    } else {
        SeoSweepPace::CatchUp(started.elapsed())
    };
    let settle = search.settle_seo_batch(lease, scan, pending, pace);
    let delay = timeout(budget, settle)
        .await
        .map_err(|_| SearchError::Unavailable)??;
    match delay {
        Some(delay) => batch.next_delay = delay,
        None => batch.lease_lost = true,
    }
    Ok(Some(batch))
}
