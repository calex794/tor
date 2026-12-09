//! AUTH-READ-04b: prove anonymous full delivery before any chapter SEO.
//! This is an internal preparation port; it does not mount a route, publish
//! a sitemap, enable indexing, issue a grant or capture reading evidence.
use crate::author_chapter_http::FreeChapterPublisher;
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;
use tor_contracts::paid_delivery::{ChapterVersionRef, PositiveId, VerifiedChapterSourcePort};
use tor_reading::{
    domain::renderer::valid_reader_length,
    repositories::PgReader,
    services::{
        paid_delivery::{read_current_encrypted_free_source, CurrentEncryptedFreePort},
        PublicChapterPage,
    },
};
use tor_search::{
    repositories::{
        seo_chapter_candidates::SeoChapterCandidate, seo_chapter_evidence::SeoDeliveryIdentity,
    },
    PgSearch, SearchError,
};

// Separate small admission budget for future server-side SEO delivery. Do
// not queue unlimited remote reads behind the existing interactive readers.
// Production mounting requires shared-pool and egress acceptance.
static REMOTE_SSR_SLOTS: Semaphore = Semaphore::const_new(4);

/// Constructed only after anonymous C and current F facts agree before
/// and after verified delivery. This is not a transferable authorization.
pub struct VerifiedGuestChapter {
    identity: SeoDeliveryIdentity,
    started_at: Instant,
    chapter: PublicChapterPage,
}

impl VerifiedGuestChapter {
    pub fn candidate(&self) -> SeoChapterCandidate {
        self.identity.candidate
    }

    pub(super) fn identity(&self) -> SeoDeliveryIdentity {
        self.identity
    }

    pub(super) fn started_at(&self) -> Instant {
        self.started_at
    }

    pub fn chapter(&self) -> &PublicChapterPage {
        &self.chapter
    }
}

/// PG-only preparation never tries to treat a bodyless shell as full text.
pub async fn prepare_pg(
    search: &PgSearch,
    reader: &PgReader,
    chapter_id: u64,
) -> Result<Option<VerifiedGuestChapter>, SearchError> {
    prepare(search, reader, chapter_id, None).await
}

/// Real configured verified SINGLE/PACK store. There is no signed-URL or
/// guest-prefix fallback. The implementation uses the same internal source
/// port as authenticated quote validation, with anonymous authority only.
#[cfg(feature = "s3-free")]
pub async fn prepare_with_store<S: tor_storage::services::free_chapter::FreeChapterStore>(
    search: &PgSearch,
    reader: &PgReader,
    chapter_id: u64,
    store: &crate::free_author_publish::PgFreeAuthorPublisher<S>,
) -> Result<Option<VerifiedGuestChapter>, SearchError> {
    prepare(search, reader, chapter_id, Some(store)).await
}

/// Explicit, trusted server-side capability. This is not a browser grant.
pub type EncryptedSeoSource<'a> = (
    &'a dyn CurrentEncryptedFreePort,
    &'a dyn VerifiedChapterSourcePort,
);

pub async fn prepare_with_encrypted_source(
    search: &PgSearch,
    reader: &PgReader,
    chapter_id: u64,
    encrypted: EncryptedSeoSource<'_>,
) -> Result<Option<VerifiedGuestChapter>, SearchError> {
    prepare_with_sources(search, reader, chapter_id, None, Some(encrypted)).await
}

pub(crate) async fn prepare(
    search: &PgSearch,
    reader: &PgReader,
    chapter_id: u64,
    source: Option<&dyn FreeChapterPublisher>,
) -> Result<Option<VerifiedGuestChapter>, SearchError> {
    prepare_with_sources(search, reader, chapter_id, source, None).await
}

pub(crate) async fn prepare_with_sources(
    search: &PgSearch,
    reader: &PgReader,
    chapter_id: u64,
    source: Option<&dyn FreeChapterPublisher>,
    encrypted: Option<EncryptedSeoSource<'_>>,
) -> Result<Option<VerifiedGuestChapter>, SearchError> {
    tokio::time::timeout(
        Duration::from_secs(20),
        prepare_inner(search, reader, chapter_id, source, encrypted),
    )
    .await
    .map_err(|_| SearchError::Unavailable)?
}

async fn prepare_inner(
    search: &PgSearch,
    reader: &PgReader,
    chapter_id: u64,
    source: Option<&dyn FreeChapterPublisher>,
    encrypted: Option<EncryptedSeoSource<'_>>,
) -> Result<Option<VerifiedGuestChapter>, SearchError> {
    let started_at = Instant::now();
    let Some(identity) = search.seo_delivery_identity(chapter_id).await? else {
        return Ok(None);
    };
    let candidate = identity.candidate;
    let Some((mut chapter, restricted)) = reader
        .public_chapter_with_transport_for_session(chapter_id, None)
        .await
        .map_err(|_| SearchError::Unavailable)?
    else {
        return Ok(None);
    };
    if restricted
        || chapter.book_id != candidate.book_id
        || chapter.version_id != candidate.version_id
    {
        return Ok(None);
    }
    if chapter.body_markdown.is_empty() {
        if source.is_none() && encrypted.is_none() {
            return Ok(None);
        }
        let _slot = REMOTE_SSR_SLOTS
            .try_acquire()
            .map_err(|_| SearchError::Unavailable)?;
        let id = i64::try_from(candidate.chapter_id).map_err(|_| SearchError::Unavailable)?;
        let version = i64::try_from(candidate.version_id).map_err(|_| SearchError::Unavailable)?;
        let Some(body) = remote_body(id, version, source, encrypted).await? else {
            return Ok(None);
        };
        chapter.body_markdown = body;
    }
    // Never promote an empty body or unsupported-size shell. The ordinary
    // safe renderer remains the only HTML rendering implementation.
    if chapter.body_markdown.trim().is_empty()
        || chapter.body_markdown.len() > 200_000
        || chapter.body_markdown.contains('\0')
        || !valid_reader_length(&chapter.body_markdown)
    {
        return Ok(None);
    }
    // Recheck the live F intersection, including SEO owner and policy, after
    // C's verified content read. The exact publication must still match.
    if search.seo_delivery_identity(chapter_id).await? != Some(identity) {
        return Ok(None);
    }
    Ok(Some(VerifiedGuestChapter {
        identity,
        started_at,
        chapter,
    }))
}

async fn remote_body(
    chapter: i64,
    version: i64,
    legacy: Option<&dyn FreeChapterPublisher>,
    encrypted: Option<EncryptedSeoSource<'_>>,
) -> Result<Option<String>, SearchError> {
    if let Some((authority, source)) = encrypted {
        let pinned = ChapterVersionRef {
            chapter_id: PositiveId::new(chapter).map_err(|_| SearchError::Unavailable)?,
            version_id: PositiveId::new(version).map_err(|_| SearchError::Unavailable)?,
        };
        if let Some(record) = authority
            .current_encrypted_free(pinned.chapter_id, None)
            .await
            .map_err(|_| SearchError::Unavailable)?
        {
            if record.pinned != pinned {
                return Ok(None);
            }
            // A selected encrypted source never downgrades on failure.
            return read_current_encrypted_free_source(authority, source, pinned, None)
                .await
                .map_err(|_| SearchError::Unavailable);
        }
    }
    match legacy {
        Some(source) => source
            .source_for_session(chapter, version, None)
            .await
            .map_err(|_| SearchError::Unavailable),
        None => Ok(None),
    }
}
