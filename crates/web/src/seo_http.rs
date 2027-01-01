//! SEO-06: read-only public sitemap and robots projection.
//! Indexing stays disabled unless the operator explicitly enables the
//! public mode AND confirms the HTTP publication barrier.
pub mod chapter_batch;
pub mod chapter_checkpoint;
pub mod chapter_delivery;
pub mod chapter_page;
pub(crate) mod chapter_publication;
pub mod chapter_refresh;
#[cfg(feature = "s3-free")]
pub mod chapter_runtime;
pub mod chapter_sitemap;
pub(crate) mod indexnow_key;
pub mod indexnow_projection;
mod indexnow_sender;
pub(crate) mod reader_activity;
pub mod runtime_policy;
pub(crate) mod structured;
mod topic_sitemap;

use super::{auth_cookies, author_chapter_http::FreeContent, pages, AppState};
use axum::{
    extract::{Path, State},
    http::{header, StatusCode},
    response::{Html, IntoResponse, Response},
    Extension,
};
use std::fmt::Write as _;
use tor_search::{
    domain::seo::{SeoBookFacts, SeoBookView, SeoMode, SeoPage, SeoSite, SeoVisibility},
    domain::seo_urls::{BookUrl, TrustedSeoOrigin},
    repositories::indexnow_book_projection::SeoSitemapBook,
    services::seo::SeoPolicy,
};

pub(super) async fn indexnow_proof(state: State<AppState>, uri: axum::http::Uri) -> Response {
    indexnow_key::serve(state, uri).await
}

fn trusted_origin() -> Option<TrustedSeoOrigin> {
    let value = std::env::var("TOR_PUBLIC_ORIGIN").ok()?;
    TrustedSeoOrigin::from_config(&value)
}

pub(crate) fn preparation_generation() -> Option<i64> {
    let policy = runtime_policy::SeoRuntimePolicy::from_environment(false).ok()?;
    if !policy.public_policy || !policy.preparation || trusted_origin().is_none() {
        return None;
    }
    std::env::var("TOR_CHAPTER_SEO_RENDER_GENERATION")
        .ok()?
        .parse::<i64>()
        .ok()
        .filter(|generation| *generation > 0)
}

fn indexing_active() -> bool {
    runtime_policy::SeoRuntimePolicy::from_environment(false).is_ok_and(|policy| policy.books)
        && trusted_origin().is_some()
}

/// A separate operator opt-in, layered on top of existing public book SEO.
pub(super) fn catalog_topic_origin() -> Option<TrustedSeoOrigin> {
    if indexing_active() && std::env::var("TOR_SEO_TAXONOMY_ENABLED").as_deref() == Ok("1") {
        trusted_origin()
    } else {
        None
    }
}

fn base_url(origin: &TrustedSeoOrigin) -> String {
    let book = BookUrl::from_id(1).expect("constant positive book id");
    origin
        .book_url(book)
        .trim_end_matches("/books/1")
        .to_owned()
}

const BOOKS_PER_SITEMAP: u64 = 10_000;
const MAX_SITEMAP_PARTS: u64 = 10_000;

fn sitemap_parts(max_id: u64) -> Option<u64> {
    if max_id == 0 {
        return Some(0);
    }
    let parts = 1 + (max_id - 1) / BOOKS_PER_SITEMAP;
    (parts <= MAX_SITEMAP_PARTS).then_some(parts)
}

fn xml_for_index(base: &str, book_parts: u64, chapter_parts: u64) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<sitemapindex xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );
    for (kind, parts) in [("books", book_parts), ("chapters", chapter_parts)] {
        for index in 0..parts {
            writeln!(
                xml,
                "  <sitemap><loc>{base}/sitemaps/{kind}/{index}</loc></sitemap>"
            )
            .expect("String");
        }
    }
    xml.push_str("</sitemapindex>\n");
    xml
}

fn xml_for_books(base: &str, rows: &[SeoSitemapBook]) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );
    for row in rows {
        if let Some(book) = BookUrl::from_id(row.id) {
            write!(xml, "  <url><loc>{base}{}</loc>", book.path()).expect("String");
            append_lastmod(&mut xml, row.last_modified_epoch);
            xml.push_str("</url>\n");
        }
    }
    xml.push_str("</urlset>\n");
    xml
}

fn append_lastmod(xml: &mut String, epoch: Option<i64>) {
    if let Some(lastmod) = epoch
        .and_then(|seconds| time::OffsetDateTime::from_unix_timestamp(seconds).ok())
        .and_then(|stamp| {
            stamp
                .format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
    {
        write!(xml, "<lastmod>{lastmod}</lastmod>").expect("String");
    }
}

pub(super) async fn robots_txt() -> Response {
    let mut body = String::from("User-agent: *\nAllow: /\n");
    if indexing_active()
        && let Some(origin) = trusted_origin()
    {
        writeln!(body, "Sitemap: {}/sitemap.xml", base_url(&origin)).expect("String");
    }
    (
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (header::CACHE_CONTROL, "public, max-age=300"),
        ],
        body,
    )
        .into_response()
}

pub(super) async fn sitemap_xml(
    State(state): State<AppState>,
    source: Option<Extension<FreeContent>>,
) -> Response {
    let Some(origin) = trusted_origin().filter(|_| indexing_active()) else {
        return xml_response(xml_for_index("", 0, 0));
    };
    let Some(search) = state.search.as_ref() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let parts = match search.seo_max_public_book_id().await {
        Ok(max_id) => match sitemap_parts(max_id) {
            Some(parts) => parts,
            None => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
        },
        Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    if let Some(publication) =
        chapter_publication::ChapterPublication::configured(&state, source.map(|source| source.0))
    {
        let Ok(map) = publication.sitemap(search).await else {
            return auth_cookies::private_response(StatusCode::SERVICE_UNAVAILABLE, &[]);
        };
        return match map.prepare_index(search, parts).await {
            Ok(xml) => xml_response(topic_sitemap::append_index(
                xml,
                catalog_topic_origin().as_ref(),
            )),
            Err(_) => auth_cookies::private_response(StatusCode::SERVICE_UNAVAILABLE, &[]),
        };
    }
    xml_response(topic_sitemap::append_index(
        xml_for_index(&base_url(&origin), parts, 0),
        catalog_topic_origin().as_ref(),
    ))
}

pub(super) async fn sitemap_topics(state: State<AppState>, kind: Path<String>) -> Response {
    topic_sitemap::sitemap_topics(state, kind).await
}

pub(super) async fn sitemap_books(
    State(state): State<AppState>,
    Path(bucket): Path<u32>,
) -> Response {
    let Some(origin) = trusted_origin().filter(|_| indexing_active()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(search) = state.search.as_ref() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let parts = match search.seo_max_public_book_id().await {
        Ok(max_id) => match sitemap_parts(max_id) {
            Some(parts) => parts,
            None => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
        },
        Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    if u64::from(bucket) >= parts {
        return StatusCode::NOT_FOUND.into_response();
    }
    match tokio::time::timeout(
        std::time::Duration::from_secs(4),
        search.seo_public_books_with_lastmod_in_bucket(bucket),
    )
    .await
    {
        Ok(Ok(rows)) => xml_response(xml_for_books(&base_url(&origin), &rows)),
        _ => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

pub(super) async fn sitemap_chapters(
    State(state): State<AppState>,
    Path(bucket): Path<u32>,
    source: Option<Extension<FreeContent>>,
) -> Response {
    let Some(publication) =
        chapter_publication::ChapterPublication::configured(&state, source.map(|source| source.0))
    else {
        return auth_cookies::private_response(StatusCode::NOT_FOUND, &[]);
    };
    if u64::from(bucket) >= MAX_SITEMAP_PARTS {
        return auth_cookies::private_response(StatusCode::NOT_FOUND, &[]);
    }
    let Some(search) = state.search.as_ref() else {
        return auth_cookies::private_response(StatusCode::SERVICE_UNAVAILABLE, &[]);
    };
    let Ok(map) = publication.sitemap(search).await else {
        return auth_cookies::private_response(StatusCode::SERVICE_UNAVAILABLE, &[]);
    };
    let prepared = map.prepare_shard(search, bucket).await;
    match prepared {
        Ok(xml) => xml_response(xml),
        Err(_) => auth_cookies::private_response(StatusCode::SERVICE_UNAVAILABLE, &[]),
    }
}

fn xml_response(xml: String) -> Response {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/xml; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        xml,
    )
        .into_response()
}

/// Only books accepted by the same F/PG gate as the sitemap may advertise
/// a canonical URL. It never changes read access or private HTML.
pub(super) async fn decorate_book(
    state: &AppState,
    book: &tor_reading::services::PublicBookPage,
    canonical_request: bool,
    html: Html<String>,
) -> Html<String> {
    let book_id = book.id;
    if !canonical_request || !indexing_active() || book.title.trim().is_empty() {
        return html;
    }
    let Some(search) = state.search.as_ref() else {
        return html;
    };
    if !matches!(search.seo_public_book_indexable(book_id).await, Ok(true)) {
        return html;
    }
    let Some(origin) = trusted_origin() else {
        return html;
    };
    let decision = SeoPolicy::new(SeoSite::Pandaolate, SeoMode::Public).decide(SeoPage::Book {
        book: SeoBookFacts {
            book_id,
            visibility: SeoVisibility::AnonymousPublic,
            has_public_content: true,
            index_owner: SeoSite::Pandaolate,
            shadow_enabled: false,
            pilot_approved: false,
        },
        view: SeoBookView::Canonical,
    });
    let Some(path) = decision
        .canonical_path
        .as_deref()
        .filter(|_| decision.indexable())
    else {
        return html;
    };
    let Some(book_url) = BookUrl::from_exact_path(path) else {
        return html;
    };
    let Some((head, _)) = html.0.split_once("</head>") else {
        return html;
    };
    if head.matches("name=\"robots\"").count() != 1
        || head.contains("rel=\"canonical\"")
        || head.contains("property=\"og:url\"")
    {
        return html;
    }
    let canonical = origin.book_url(book_url);
    let schema = structured::graph("Book", &book.title, &canonical, None);
    let url = pages::escape_html(&canonical);
    let old = "<meta name=\"robots\" content=\"noindex,follow\">";
    let old_strict = "<meta name=\"robots\" content=\"noindex,nofollow\">";
    let replacement = format!(
        "<meta name=\"robots\" content=\"index,follow\">\n<link rel=\"canonical\" href=\"{url}\">\n<meta property=\"og:url\" content=\"{url}\">{schema}",
    );
    if head.contains(old) {
        Html(html.0.replacen(old, &replacement, 1))
    } else if head.contains(old_strict) {
        Html(html.0.replacen(old_strict, &replacement, 1))
    } else {
        // Do not generate a second robots tag or an unaudited canonical.
        html
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seo_06_xml_is_bounded_and_uses_only_numeric_book_identity() {
        let rows = [
            SeoSitemapBook {
                id: 1,
                last_modified_epoch: None,
            },
            SeoSitemapBook {
                id: 42,
                last_modified_epoch: Some(1_577_836_800),
            },
            SeoSitemapBook {
                id: 0,
                last_modified_epoch: None,
            },
        ];
        let xml = xml_for_books("https://pandaolate.ru", &rows);
        assert!(xml.contains("<lastmod>2020-01-01T00:00:00Z</lastmod>"));
        assert_eq!(xml.matches("<lastmod>").count(), 1);
        assert_eq!(xml.matches("<loc>").count(), 2);
        assert!(xml.contains("<loc>https://pandaolate.ru/books/42</loc>"));
        assert!(!xml.contains("/books/0</loc>"));
    }

    #[test]
    fn seo_06_sitemap_index_splits_100k_books_without_offset() {
        assert_eq!(sitemap_parts(0), Some(0));
        assert_eq!(sitemap_parts(1), Some(1));
        assert_eq!(sitemap_parts(10_000), Some(1));
        assert_eq!(sitemap_parts(10_001), Some(2));
        assert_eq!(sitemap_parts(100_000), Some(10));
        assert_eq!(sitemap_parts(100_001), Some(11));
        assert_eq!(sitemap_parts(100_000_001), None);
        let xml = xml_for_index("https://pandaolate.ru", 10, 0);
        assert_eq!(xml.matches("<sitemap>").count(), 10);
        assert!(xml.contains("/sitemaps/books/9"));
    }

    #[test]
    fn seo_06_trusted_origin_rejects_host_poisoning() {
        assert!(TrustedSeoOrigin::from_config("https://pandaolate.ru").is_some());
        assert!(TrustedSeoOrigin::from_config("https://pandaolate.ru@evil.example").is_none());
    }
}
