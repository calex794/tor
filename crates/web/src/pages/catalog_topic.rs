//! Server-rendered heading and metadata for a single canonical catalogue facet.
use super::seo_head;
use tor_search::{
    domain::{
        seo::{SeoMode, SeoSite},
        seo_urls::{CatalogTopic, CatalogTopicKind, TrustedSeoOrigin},
    },
    services::seo::SeoPolicy,
};

pub(crate) struct CatalogTopicPresentation {
    pub title: String,
    pub description: String,
    pub head: String,
}

impl CatalogTopicPresentation {
    pub(crate) fn new(
        topic: &CatalogTopic,
        anonymous: bool,
        published_books: usize,
        origin: Option<&TrustedSeoOrigin>,
    ) -> Self {
        let name = topic.name();
        let title = match topic.kind() {
            CatalogTopicKind::Genre => format!("Книги жанра «{name}»"),
            CatalogTopicKind::Tag => format!("Книги с тегом «{name}»"),
            CatalogTopicKind::Fandom => format!("Книги по фэндому «{name}»"),
        };
        let description = format!(
            "{title}. На первой странице произведений с опубликованными главами — {published_books}. Откройте книгу, чтобы увидеть аннотацию и оглавление."
        );
        let mode = if origin.is_some() {
            SeoMode::Public
        } else {
            SeoMode::Disabled
        };
        let decision = SeoPolicy::new(SeoSite::Pandaolate, mode).decide_catalog_topic(
            topic,
            true,
            anonymous,
            published_books,
        );
        let head = seo_head::catalog_topic_head(topic, &title, &description, &decision, origin);
        Self {
            title,
            description,
            head,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topic_metadata_is_canonical_only_with_explicit_public_scope_and_real_content() {
        let origin = TrustedSeoOrigin::from_config("https://pandaolate.ru").unwrap();
        for kind in [
            CatalogTopicKind::Genre,
            CatalogTopicKind::Tag,
            CatalogTopicKind::Fandom,
        ] {
            let topic = CatalogTopic::new(kind, "a & b").unwrap();
            let page = CatalogTopicPresentation::new(&topic, true, 5, Some(&origin));
            assert!(page.title.contains("a & b"));
            assert!(page.head.contains(r#"content="index,follow""#));
            assert_eq!(page.head.matches(r#"name="robots""#).count(), 1);
            assert_eq!(page.head.matches(r#"rel="canonical""#).count(), 1);
            assert!(page.head.contains(&origin.catalog_topic_url(&topic)));
            assert!(page.head.contains("a &amp; b"));
            for denied in [
                CatalogTopicPresentation::new(&topic, true, 4, Some(&origin)),
                CatalogTopicPresentation::new(&topic, false, 20, Some(&origin)),
                CatalogTopicPresentation::new(&topic, true, 20, None),
            ] {
                assert!(denied.head.contains("noindex, nofollow"));
                assert!(!denied.head.contains(r#"rel="canonical""#));
            }
        }
    }
}
