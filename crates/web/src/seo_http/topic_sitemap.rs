//! Public XML for a finite set of canonical, live catalogue topics.
use super::{base_url, catalog_topic_origin, xml_response};
use crate::AppState;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use std::{fmt::Write as _, time::Duration};
use tor_search::domain::seo_urls::{
    CatalogTopic, CatalogTopicKind, TrustedSeoOrigin, TOPIC_SITEMAP_LIMIT,
};

pub(super) fn append_index(mut xml: String, origin: Option<&TrustedSeoOrigin>) -> String {
    if let Some(origin) = origin {
        let base = base_url(origin);
        let mut entries = String::new();
        for kind in ["genre", "tag", "fandom"] {
            writeln!(
                entries,
                "  <sitemap><loc>{base}/sitemaps/topics/{kind}</loc></sitemap>"
            )
            .expect("String");
        }
        xml = xml.replacen("</sitemapindex>", &format!("{entries}</sitemapindex>"), 1);
    }
    xml
}

fn xml_for_topics(origin: &TrustedSeoOrigin, topics: &[(CatalogTopic, Option<i64>)]) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );
    for (topic, epoch) in topics {
        // Canonical component encoding permits no raw XML metacharacters.
        write!(xml, "  <url><loc>{}</loc>", origin.catalog_topic_url(topic)).expect("String");
        super::append_lastmod(&mut xml, *epoch);
        xml.push_str("</url>\n");
    }
    xml.push_str("</urlset>\n");
    xml
}

pub(crate) async fn sitemap_topics(
    State(state): State<AppState>,
    Path(kind): Path<String>,
) -> Response {
    let Some(kind) = CatalogTopicKind::parse(&kind) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(origin) = catalog_topic_origin() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(search) = state.search.as_ref() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    match tokio::time::timeout(Duration::from_secs(4), search.seo_catalog_topic_rows(kind)).await {
        Ok(Ok(topics)) if topics.len() <= TOPIC_SITEMAP_LIMIT => {
            xml_response(xml_for_topics(&origin, &topics))
        }
        _ => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topic_sitemap_has_three_opt_in_shards_and_safe_urls() {
        let origin = TrustedSeoOrigin::from_config("https://pandaolate.ru").unwrap();
        let base = super::super::xml_for_index("https://pandaolate.ru", 1, 2);
        assert_eq!(append_index(base.clone(), None), base);
        let index = append_index(base, Some(&origin));
        assert_eq!(index.matches("<sitemap>").count(), 6);
        for kind in ["genre", "tag", "fandom"] {
            assert!(index.contains(&format!("/sitemaps/topics/{kind}</loc>")));
        }
        let topic = CatalogTopic::new(CatalogTopicKind::Tag, "a & b / <c>").unwrap();
        let xml = xml_for_topics(&origin, &[(topic.clone(), Some(1))]);
        assert!(xml.contains("<lastmod>1970-01-01T00:00:01Z</lastmod>"));
        assert!(!xml_for_topics(&origin, &[(topic, None)]).contains("lastmod"));
        assert!(xml.contains("/catalog?tag=a%20%26%20b%20%2F%20%3Cc%3E</loc>"));
        assert!(!xml.contains("<c>"));
    }
}
