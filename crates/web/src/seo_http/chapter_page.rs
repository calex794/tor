//! AUTH-READ-04c1: render only an already verified anonymous FULL chapter.
//! This preparation port is not a mounted HTTP route. The runtime must
//! enforce its existing global SEO barrier and a reviewed chapter generation.
use super::chapter_delivery::VerifiedGuestChapter;
use crate::{auth_cookies, pages, public_reader_http::free_reader_csp};
use axum::{
    http::{header, HeaderValue},
    response::{Html, Response},
};
use sha2::{Digest, Sha256};
use std::{
    future::Future,
    time::{Duration, Instant},
};
use tor_search::{
    domain::{
        seo::{
            SeoBookFacts, SeoChapterAccess, SeoChapterFacts, SeoChapterGuestText, SeoMode, SeoPage,
            SeoSite, SeoVisibility,
        },
        seo_urls::{ChapterUrl, TrustedSeoOrigin},
    },
    repositories::{
        seo_chapter_candidates::SeoChapterCandidate, seo_chapter_evidence::SeoDeliveryEvidence,
    },
    services::seo::SeoPolicy,
    PgSearch, SearchError,
};

/// Indexing metadata and SSR are prepared together from the same exact proof.
/// This is not a durable receipt and must not be cached as sitemap authority.
pub struct PreparedGuestChapterPage {
    evidence: SeoDeliveryEvidence,
    started_at: Instant,
    canonical_url: String,
    response: Response,
}

impl PreparedGuestChapterPage {
    pub fn identity(&self) -> SeoChapterCandidate {
        self.evidence.identity.candidate
    }

    /// Only a successfully prepared canonical full SSR page can reach this
    /// trusted persistence bridge. F rechecks live metadata and source SHA.
    pub fn persist_evidence<'a>(
        &self,
        search: &'a PgSearch,
        render_generation: i64,
    ) -> impl Future<Output = Result<bool, SearchError>> + Send + use<'a> {
        let started_at = self.started_at;
        let evidence = self.evidence;
        async move {
            let Some(remaining) = Duration::from_secs(30).checked_sub(started_at.elapsed()) else {
                return Ok(false);
            };
            tokio::time::timeout(
                remaining,
                search.record_seo_delivery_evidence(render_generation, evidence),
            )
            .await
            .map_err(|_| SearchError::Unavailable)?
        }
    }

    pub fn canonical_url(&self) -> &str {
        &self.canonical_url
    }

    pub fn into_response(self) -> Response {
        self.response
    }
}

/// No User-Agent, session or request Host participates in this decision.
/// Only the exact canonical request target (path and optional query) is
/// accepted. Pilot remains closed because the live candidate has no pilot
/// approval. The existing renderer receives the verified full body.
pub fn prepare_page(
    proof: &VerifiedGuestChapter,
    mode: SeoMode,
    origin: &TrustedSeoOrigin,
    request_target: &str,
) -> Option<PreparedGuestChapterPage> {
    let html = pages::reader_with_login_link(proof.chapter(), Some(proof.candidate().chapter_id));
    prepare_rendered_page(proof, mode, origin, request_target, html)
}

/// H-only bridge for the actual public reader HTML. Callers must render
/// the exact verified chapter and never accept request-supplied HTML.
pub(super) fn prepare_rendered_page(
    proof: &VerifiedGuestChapter,
    mode: SeoMode,
    origin: &TrustedSeoOrigin,
    request_target: &str,
    html: Html<String>,
) -> Option<PreparedGuestChapterPage> {
    let identity = proof.candidate();
    let chapter_url = ChapterUrl::from_id(identity.chapter_id)?;
    if !chapter_url.matches_path(request_target) {
        return None;
    }
    let decision =
        SeoPolicy::new(SeoSite::Pandaolate, mode).decide(SeoPage::Chapter(SeoChapterFacts {
            chapter_id: identity.chapter_id,
            guest_text: SeoChapterGuestText::Full,
            book: SeoBookFacts {
                book_id: identity.book_id,
                visibility: SeoVisibility::AnonymousPublic,
                has_public_content: true,
                // The verified F candidate already intersects effective
                // Pandaolate ownership (including disabled Shadow fallback).
                index_owner: SeoSite::Pandaolate,
                shadow_enabled: false,
                pilot_approved: false,
            },
            visibility: SeoVisibility::AnonymousPublic,
            access: SeoChapterAccess::Free,
            has_public_version: true,
        }));
    if !decision.indexable()
        || !decision.sitemap_included
        || decision
            .canonical_path
            .as_deref()
            .and_then(ChapterUrl::from_exact_path)
            != Some(chapter_url)
    {
        return None;
    }
    let canonical_url = origin.chapter_url(chapter_url);
    let mut html = indexed_head(html, &canonical_url, decision.robots.meta())?;
    let book = tor_search::domain::seo_urls::BookUrl::from_id(identity.book_id)?;
    let parent = origin.book_url(book);
    let chapter = proof.chapter();
    let schema = super::structured::graph(
        "Chapter",
        &chapter.chapter_title,
        &canonical_url,
        Some((&chapter.book_title, &parent)),
    );
    let end = html.0.find("</head>")?;
    html.0.insert_str(end, &schema);
    let csp = free_reader_csp(false).ok()?;
    let mut response = auth_cookies::private_response(html, &[]);
    response
        .headers_mut()
        .insert("content-security-policy", csp);
    response
        .headers_mut()
        .insert(header::VARY, HeaderValue::from_static("Cookie"));
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static(decision.robots.meta()),
    );
    let body = proof.chapter().body_markdown.as_bytes();
    Some(PreparedGuestChapterPage {
        evidence: SeoDeliveryEvidence {
            identity: proof.identity(),
            body_sha256: Sha256::digest(body).into(),
            body_bytes: i32::try_from(body.len()).ok()?,
        },
        started_at: proof.started_at(),
        canonical_url,
        response,
    })
}

fn indexed_head(mut html: Html<String>, canonical: &str, robots: &str) -> Option<Html<String>> {
    // Replace only the server-generated default robots tag inside <head>.
    // Never search the untrusted chapter body for an insertion marker.
    let (head, _) = html.0.split_once("</head>")?;
    let old = "<meta name=\"robots\" content=\"noindex, nofollow\">";
    if head.matches(old).count() != 1
        || head.matches("name=\"robots\"").count() != 1
        || head.contains("rel=\"canonical\"")
        || head.contains("property=\"og:url\"")
    {
        return None;
    }
    let start = head.find(old)?;
    let url = pages::escape_html(canonical);
    let metadata = format!(
        "<meta name=\"robots\" content=\"{robots}\">\n<link rel=\"canonical\" href=\"{url}\">\n<meta property=\"og:url\" content=\"{url}\">"
    );
    // The verified match lies entirely in head. Reuse the owned page buffer
    // instead of allocating another copy of the complete chapter.
    html.0.replace_range(start..start + old.len(), &metadata);
    Some(html)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn head_replacement_is_exact_and_never_uses_body_markers() {
        let marker = "<meta name=\"robots\" content=\"noindex, nofollow\">";
        let canonical = "https://pandaolate.ru/reader/42";
        let html = Html(format!("<head>{marker}</head><body>{marker}</body>"));
        let rendered = indexed_head(html, canonical, "index,follow").unwrap().0;
        let (head, body) = rendered.split_once("</head>").unwrap();
        assert_eq!(head.matches("name=\"robots\"").count(), 1);
        assert_eq!(head.matches("rel=\"canonical\"").count(), 1);
        assert_eq!(body, format!("<body>{marker}</body>"));
        assert_eq!(
            head,
            format!(
                "<head><meta name=\"robots\" content=\"index,follow\">\n<link rel=\"canonical\" href=\"{canonical}\">\n<meta property=\"og:url\" content=\"{canonical}\">"
            )
        );

        for bad in [
            format!("<head></head><body>{marker}</body>"),
            format!("<head>{marker}{marker}</head>"),
            format!("<head>{marker}<link rel=\"canonical\" href=\"/wrong\"></head>"),
        ] {
            assert!(indexed_head(Html(bad), canonical, "index,follow").is_none());
        }
    }
}
