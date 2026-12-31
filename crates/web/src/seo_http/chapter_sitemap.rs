//! AUTH-READ-04d1: prepare chapter XML without mounting any HTTP route.
//! Both the existing global and separate chapter publication gates must
//! be satisfied. The reviewed generation is server-owned, never a request.
use super::{base_url, sitemap_parts, xml_for_index, MAX_SITEMAP_PARTS};
use std::{fmt::Write as _, time::Duration};
use tor_search::{
    domain::{
        seo::SeoMode,
        seo_urls::{ChapterUrl, TrustedSeoOrigin},
    },
    repositories::seo_chapter_evidence::SeoSitemapChapter,
    PgSearch, SearchError,
};

const QUERY_BUDGET: Duration = Duration::from_secs(4);

pub struct ChapterSitemap {
    origin: TrustedSeoOrigin,
    render_generation: i64,
}

impl ChapterSitemap {
    pub fn new(
        mode: SeoMode,
        http_ready: bool,
        chapter_http_ready: bool,
        origin: TrustedSeoOrigin,
        render_generation: i64,
    ) -> Option<Self> {
        if mode != SeoMode::Public || !http_ready || !chapter_http_ready || render_generation <= 0 {
            return None;
        }
        Some(Self {
            origin,
            render_generation,
        })
    }

    /// Reuse the existing sitemap index. Numeric gaps may yield empty
    /// shards, but only live verified chapter IDs are emitted in them.
    /// A timeout or overflow is an error, never a fabricated empty map.
    pub async fn prepare_index(
        &self,
        search: &PgSearch,
        book_parts: u64,
    ) -> Result<String, SearchError> {
        if book_parts > MAX_SITEMAP_PARTS {
            return Err(SearchError::Invalid);
        }
        let max_id = tokio::time::timeout(
            QUERY_BUDGET,
            search.seo_max_verified_chapter_id(self.render_generation),
        )
        .await
        .map_err(|_| SearchError::Unavailable)??;
        let chapter_parts = sitemap_parts(max_id).ok_or(SearchError::Unavailable)?;
        Ok(xml_for_index(
            &base_url(&self.origin),
            book_parts,
            chapter_parts,
        ))
    }

    /// One bounded metadata query, no body or S3 reads, even when all
    /// 10,000 chapter IDs in this range qualify for indexing.
    pub async fn prepare_shard(
        &self,
        search: &PgSearch,
        bucket: u32,
    ) -> Result<String, SearchError> {
        if u64::from(bucket) >= MAX_SITEMAP_PARTS {
            return Err(SearchError::Invalid);
        }
        let candidates = tokio::time::timeout(
            QUERY_BUDGET,
            search.seo_verified_chapters_with_lastmod_in_bucket(self.render_generation, bucket),
        )
        .await
        .map_err(|_| SearchError::Unavailable)??;
        xml_for_chapters(&self.origin, &candidates)
    }
}

fn xml_for_chapters(
    origin: &TrustedSeoOrigin,
    candidates: &[SeoSitemapChapter],
) -> Result<String, SearchError> {
    if candidates.len() > 10_000 {
        return Err(SearchError::Unavailable);
    }
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );
    for row in candidates {
        let chapter =
            ChapterUrl::from_id(row.candidate.chapter_id).ok_or(SearchError::Unavailable)?;
        write!(xml, "  <url><loc>{}</loc>", origin.chapter_url(chapter)).expect("String");
        if let Some(lastmod) = row
            .last_modified_epoch
            .and_then(|seconds| time::OffsetDateTime::from_unix_timestamp(seconds).ok())
            .and_then(|stamp| {
                stamp
                    .format(&time::format_description::well_known::Rfc3339)
                    .ok()
            })
        {
            write!(xml, "<lastmod>{lastmod}</lastmod>").expect("String");
        }
        xml.push_str("</url>\n");
    }
    xml.push_str("</urlset>\n");
    Ok(xml)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chapter_sitemap_requires_both_publication_barriers() {
        let origin = TrustedSeoOrigin::from_config("https://pandaolate.ru").unwrap();
        for mode in [SeoMode::Disabled, SeoMode::Pilot, SeoMode::Public] {
            for http in [false, true] {
                for chapter in [false, true] {
                    let gate = ChapterSitemap::new(mode, http, chapter, origin.clone(), 1);
                    assert_eq!(gate.is_some(), mode == SeoMode::Public && http && chapter);
                }
            }
        }
        assert!(ChapterSitemap::new(SeoMode::Public, true, true, origin, 0).is_none());
    }

    #[test]
    fn combined_index_keeps_existing_book_urls_and_numeric_chapter_shards() {
        let xml = xml_for_index("https://pandaolate.ru", 2, 10);
        assert_eq!(xml.matches("<sitemap>").count(), 12);
        assert!(xml.contains("/sitemaps/books/1</loc>"));
        assert!(xml.contains("/sitemaps/chapters/9</loc>"));
        assert!(!xml.contains("/sitemaps/chapters/10</loc>"));
        assert_eq!(sitemap_parts(100_000), Some(10));
        assert_eq!(sitemap_parts(100_000_001), None);
    }
}
