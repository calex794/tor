//! One closed-by-default publication gate for actual reader and sitemap HTTP.
use super::{
    chapter_delivery::{self, VerifiedGuestChapter},
    chapter_page,
    chapter_sitemap::ChapterSitemap,
    runtime_policy::SeoRuntimePolicy,
    trusted_origin, BOOKS_PER_SITEMAP, MAX_SITEMAP_PARTS,
};
use crate::{author_chapter_http::FreeContent, AppState};
use axum::{
    http::Uri,
    response::{Html, Response},
};
use tor_search::{
    domain::{
        seo::SeoMode,
        seo_urls::{ChapterUrl, TrustedSeoOrigin},
    },
    SearchError,
};

pub(crate) struct ChapterPublication {
    origin: TrustedSeoOrigin,
    generation: i64,
    source: FreeContent,
}

impl ChapterPublication {
    pub(crate) fn configured(state: &AppState, source: Option<FreeContent>) -> Option<Self> {
        // The global book gate alone cannot activate chapter publication.
        // Require an actual configured verified FREE source on this router:
        // a PG-only or demo process cannot advertise bodyless S3 receipts.
        if !SeoRuntimePolicy::from_environment(false).is_ok_and(|policy| policy.chapters)
            || state.follow_control.is_none()
            || state.reader.is_none()
            || state.search.is_none()
        {
            return None;
        }
        let generation = std::env::var("TOR_CHAPTER_SEO_RENDER_GENERATION")
            .ok()?
            .parse::<i64>()
            .ok()
            .filter(|value| *value > 0)?;
        Some(Self {
            origin: trusted_origin()?,
            generation,
            source: source?,
        })
    }

    pub(crate) async fn sitemap(
        &self,
        search: &tor_search::PgSearch,
    ) -> Result<ChapterSitemap, SearchError> {
        let rollout = tokio::time::timeout(
            std::time::Duration::from_secs(4),
            search.seo_rollout(self.generation),
        )
        .await
        .map_err(|_| SearchError::Unavailable)??;
        ChapterSitemap::new(
            SeoMode::Public,
            true,
            true,
            self.origin.clone(),
            rollout.active,
        )
        .ok_or(SearchError::Unavailable)
    }

    pub(crate) async fn prepare(
        &self,
        state: &AppState,
        id: u64,
        encrypted: Option<chapter_delivery::EncryptedSeoSource<'_>>,
    ) -> Result<Option<VerifiedGuestChapter>, SearchError> {
        let search = state.search.as_ref().ok_or(SearchError::Unavailable)?;
        let reader = state.reader.as_ref().ok_or(SearchError::Unavailable)?;
        chapter_delivery::prepare_with_sources(
            search,
            reader,
            id,
            Some(self.source.0.as_ref()),
            encrypted,
        )
        .await
    }

    pub(crate) async fn publish(
        &self,
        state: &AppState,
        proof: &VerifiedGuestChapter,
        html: Html<String>,
    ) -> Result<Response, SearchError> {
        let search = state.search.as_ref().ok_or(SearchError::Unavailable)?;
        let path = format!("/reader/{}", proof.candidate().chapter_id);
        let page =
            chapter_page::prepare_rendered_page(proof, SeoMode::Public, &self.origin, &path, html)
                .ok_or(SearchError::Unavailable)?;
        if !page.persist_evidence(search, self.generation).await? {
            return Err(SearchError::Unavailable);
        }
        Ok(page.into_response())
    }
}

/// No decoded alias, query, oversized identity, private URL or user-agent
/// can enter the canonical publication branch.
pub(crate) fn matches_reader(id: u64, uri: &Uri) -> bool {
    id <= BOOKS_PER_SITEMAP * MAX_SITEMAP_PARTS
        && uri
            .path_and_query()
            .and_then(|target| ChapterUrl::from_exact_path(target.as_str()))
            .is_some_and(|chapter| chapter.id() == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exact_in_range_reader_targets_can_publish() {
        for (id, target, allowed) in [
            (42, "/reader/42", true),
            (42, "/reader/042", false),
            (42, "/reader/42?", false),
            (42, "/reader/42?comment=ok", false),
            (42, "/reader/43", false),
            (42, "/reader/%34%32", false),
            (42, "/read/42", false),
            (0, "/reader/0", false),
            (100_000_000, "/reader/100000000", true),
            (100_000_001, "/reader/100000001", false),
        ] {
            assert_eq!(matches_reader(id, &target.parse().unwrap()), allowed);
        }
    }
}
