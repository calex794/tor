//! Reuse the existing SEO worker and ChapterPublished event cursor.
//! Projection is explicitly opt-in and does not send anything externally.
use super::{catalog_topic_origin, runtime_policy::SeoRuntimePolicy, trusted_origin};
use std::time::Duration;
use tor_search::{domain::indexnow::IndexNowScope, PgSearch, SearchError};

pub(super) fn requested() -> bool {
    std::env::var("TOR_INDEXNOW_ENABLED").as_deref() == Ok("1")
        && SeoRuntimePolicy::from_environment(false).is_ok_and(|policy| policy.chapters)
        && trusted_origin().is_some()
}

pub(super) async fn active_scope(
    search: &PgSearch,
    configured: i64,
) -> Result<Option<IndexNowScope>, SearchError> {
    if !requested() {
        return Ok(None);
    }
    let active = tokio::time::timeout(Duration::from_secs(2), search.seo_rollout(configured))
        .await
        .map_err(|_| SearchError::Unavailable)??
        .active;
    Ok(IndexNowScope::new(
        true,
        Some(active),
        catalog_topic_origin().is_some(),
    ))
}

pub(super) async fn publication_hint(
    search: &PgSearch,
    configured: i64,
    chapter_id: u64,
) -> Result<(), SearchError> {
    if let Some(scope) = active_scope(search, configured).await? {
        search
            .indexnow_reconcile_chapter_hint(scope, chapter_id)
            .await?;
    }
    Ok(())
}

#[cfg(feature = "s3-free")]
pub(super) async fn reconcile(
    search: &PgSearch,
    configured: i64,
    lane: u8,
) -> Result<(), SearchError> {
    if let Some(scope) = active_scope(search, configured).await? {
        match lane {
            1 => {
                search.indexnow_reconcile_books(scope).await?;
            }
            2 if scope.topics_enabled() => {
                search.indexnow_reconcile_topics(scope).await?;
            }
            _ => {
                search.indexnow_reconcile_chapters(scope).await?;
            }
        }
    }
    Ok(())
}
