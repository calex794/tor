//! AUTH-READ-04c2b1: one bounded refresh step, not a mounted runtime.
//! The caller owns scheduling and a durable sweep checkpoint. No second
//! queue, reader grant, signed URL or full text is persisted here.
use super::{chapter_delivery, chapter_delivery::EncryptedSeoSource, chapter_page};
use crate::author_chapter_http::FreeChapterPublisher;
use std::time::Duration;
use tor_reading::repositories::PgReader;
use tor_search::{
    domain::{seo::SeoMode, seo_urls::TrustedSeoOrigin},
    repositories::seo_chapter_evidence::{SeoEvidenceScan, SeoEvidenceWindow},
    PgSearch, SearchError,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RefreshOutcome {
    NoCandidate,
    Stored,
    RetryNextSweep,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RefreshStep {
    pub scan: SeoEvidenceScan,
    pub outcome: RefreshOutcome,
}

pub async fn refresh_pg(
    search: &PgSearch,
    reader: &PgReader,
    mode: SeoMode,
    origin: &TrustedSeoOrigin,
    window: SeoEvidenceWindow,
) -> Result<RefreshStep, SearchError> {
    refresh(search, reader, mode, origin, window, (None, None)).await
}

#[cfg(feature = "s3-free")]
pub async fn refresh_with_store<S: tor_storage::services::free_chapter::FreeChapterStore>(
    search: &PgSearch,
    reader: &PgReader,
    mode: SeoMode,
    origin: &TrustedSeoOrigin,
    window: SeoEvidenceWindow,
    store: &crate::free_author_publish::PgFreeAuthorPublisher<S>,
) -> Result<RefreshStep, SearchError> {
    refresh(search, reader, mode, origin, window, (Some(store), None)).await
}

/// Explicit verified encrypted source, with the same bounded scan and evidence write.
pub async fn refresh_with_encrypted_source(
    search: &PgSearch,
    reader: &PgReader,
    mode: SeoMode,
    origin: &TrustedSeoOrigin,
    window: SeoEvidenceWindow,
    encrypted: EncryptedSeoSource<'_>,
) -> Result<RefreshStep, SearchError> {
    refresh(
        search,
        reader,
        mode,
        origin,
        window,
        (None, Some(encrypted)),
    )
    .await
}

pub(super) type RefreshSources<'a> = (
    Option<&'a dyn FreeChapterPublisher>,
    Option<EncryptedSeoSource<'a>>,
);

pub(super) async fn refresh(
    search: &PgSearch,
    reader: &PgReader,
    mode: SeoMode,
    origin: &TrustedSeoOrigin,
    window: SeoEvidenceWindow,
    sources: RefreshSources<'_>,
) -> Result<RefreshStep, SearchError> {
    // Disabled or unapproved pilot cannot even scan or read a source.
    if mode != SeoMode::Public {
        return Err(SearchError::Invalid);
    }
    super::reader_activity::READERS.yield_to_readers().await;
    let scan = tokio::time::timeout(
        Duration::from_secs(4),
        search.seo_evidence_refresh_scan(window),
    )
    .await
    .map_err(|_| SearchError::Unavailable)??;
    let outcome = match scan.chapter_id {
        None => RefreshOutcome::NoCandidate,
        Some(id) => {
            // A source failure must not starve later chapters. The next
            // sweep revisits this chapter; the live map gate stays closed.
            match chapter_delivery::prepare_with_sources(search, reader, id, sources.0, sources.1)
                .await
            {
                Ok(Some(proof)) => {
                    let path = format!("/reader/{id}");
                    match chapter_page::prepare_page(&proof, mode, origin, &path) {
                        Some(page) => {
                            if matches!(
                                page.persist_evidence(search, window.render_generation)
                                    .await,
                                Ok(true)
                            ) {
                                RefreshOutcome::Stored
                            } else {
                                RefreshOutcome::RetryNextSweep
                            }
                        }
                        None => RefreshOutcome::RetryNextSweep,
                    }
                }
                _ => RefreshOutcome::RetryNextSweep,
            }
        }
    };
    Ok(RefreshStep { scan, outcome })
}
