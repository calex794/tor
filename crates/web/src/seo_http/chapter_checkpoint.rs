//! AUTH-READ-04c2b2: resume one bounded refresh step after a restart.
//! No startup, public route or production activation in this slice.
use super::chapter_refresh::{self, RefreshSources, RefreshStep};
use std::time::Duration;
use tor_reading::repositories::PgReader;
use tor_search::{
    domain::{seo::SeoMode, seo_urls::TrustedSeoOrigin},
    PgSearch, SearchError,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SweepOutcome {
    Idle,
    Advanced(RefreshStep),
    LeaseLost,
}

pub async fn advance_pg(
    search: &PgSearch,
    reader: &PgReader,
    mode: SeoMode,
    origin: &TrustedSeoOrigin,
    render_generation: i64,
) -> Result<SweepOutcome, SearchError> {
    advance(
        search,
        reader,
        mode,
        origin,
        render_generation,
        (None, None),
    )
    .await
}

#[cfg(feature = "s3-free")]
pub async fn advance_with_store<S: tor_storage::services::free_chapter::FreeChapterStore>(
    search: &PgSearch,
    reader: &PgReader,
    mode: SeoMode,
    origin: &TrustedSeoOrigin,
    render_generation: i64,
    store: &crate::free_author_publish::PgFreeAuthorPublisher<S>,
) -> Result<SweepOutcome, SearchError> {
    advance(
        search,
        reader,
        mode,
        origin,
        render_generation,
        (Some(store), None),
    )
    .await
}

pub(super) async fn advance(
    search: &PgSearch,
    reader: &PgReader,
    mode: SeoMode,
    origin: &TrustedSeoOrigin,
    render_generation: i64,
    sources: RefreshSources<'_>,
) -> Result<SweepOutcome, SearchError> {
    if mode != SeoMode::Public {
        return Err(SearchError::Invalid);
    }
    let lease = tokio::time::timeout(
        Duration::from_secs(4),
        search.claim_seo_sweep(render_generation),
    )
    .await
    .map_err(|_| SearchError::Unavailable)??;
    let Some(lease) = lease else {
        return Ok(SweepOutcome::Idle);
    };
    let step =
        chapter_refresh::refresh(search, reader, mode, origin, lease.window(), sources).await?;
    let settled = tokio::time::timeout(
        Duration::from_secs(4),
        search.settle_seo_sweep(lease, step.scan),
    )
    .await
    .map_err(|_| SearchError::Unavailable)??;
    Ok(if settled {
        SweepOutcome::Advanced(step)
    } else {
        SweepOutcome::LeaseLost
    })
}
