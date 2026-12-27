//! Stable public book identity. Neither title nor editable slug affects the URL.
//! This module does not decide whether a book is visible or indexable.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BookUrl(u64);

impl BookUrl {
    pub fn from_id(id: u64) -> Option<Self> {
        (id > 0).then_some(Self(id))
    }

    pub fn from_exact_path(path: &str) -> Option<Self> {
        Self::from_id(parse_numeric_path(path, "/books/")?)
    }

    pub fn matches_path(self, path: &str) -> bool {
        Self::from_exact_path(path) == Some(self)
    }

    pub fn id(self) -> u64 {
        self.0
    }

    pub fn path(self) -> String {
        format!("/books/{}", self.0)
    }
}

/// Stable identity of the single canonical public reader route.
/// Editable titles, query strings, percent-encoded aliases and private
/// reader routes never supply the canonical identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChapterUrl(u64);

impl ChapterUrl {
    pub fn from_id(id: u64) -> Option<Self> {
        (id > 0).then_some(Self(id))
    }

    pub fn from_exact_path(path: &str) -> Option<Self> {
        Self::from_id(parse_numeric_path(path, "/reader/")?)
    }

    pub fn matches_path(self, path: &str) -> bool {
        Self::from_exact_path(path) == Some(self)
    }

    pub fn id(self) -> u64 {
        self.0
    }

    pub fn path(self) -> String {
        format!("/reader/{}", self.0)
    }
}

fn parse_numeric_path(path: &str, prefix: &str) -> Option<u64> {
    let raw = path.strip_prefix(prefix)?;
    if raw.is_empty() || raw.starts_with('0') || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    raw.parse().ok()
}

/// One normalized, public catalogue facet. No free-text query, personal
/// filter, cursor, or combination of facets can become a topic identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CatalogTopicKind {
    Genre,
    Tag,
    Fandom,
}

pub const TOPIC_MIN_PUBLISHED_BOOKS: usize = 5;
pub const TOPIC_FIRST_PAGE_SIZE: usize = 20;
pub const TOPIC_SITEMAP_LIMIT: usize = 1_000;

impl CatalogTopicKind {
    pub fn parse(key: &str) -> Option<Self> {
        match key {
            "genre" => Some(Self::Genre),
            "tag" => Some(Self::Tag),
            "fandom" => Some(Self::Fandom),
            _ => None,
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::Genre => "genre",
            Self::Tag => "tag",
            Self::Fandom => "fandom",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CatalogTopic {
    kind: CatalogTopicKind,
    name: String,
}

impl CatalogTopic {
    pub fn new(kind: CatalogTopicKind, name: &str) -> Option<Self> {
        let name = super::normalize_genre(Some(name)).ok().flatten()?;
        Some(Self { kind, name })
    }

    pub fn from_facets(
        genre: Option<&str>,
        tag: Option<&str>,
        fandom: Option<&str>,
    ) -> Option<Self> {
        match (genre, tag, fandom) {
            (Some(name), None, None) => Self::new(CatalogTopicKind::Genre, name),
            (None, Some(name), None) => Self::new(CatalogTopicKind::Tag, name),
            (None, None, Some(name)) => Self::new(CatalogTopicKind::Fandom, name),
            _ => None,
        }
    }

    pub fn kind(&self) -> CatalogTopicKind {
        self.kind
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn path(&self) -> String {
        format!(
            "/catalog?{}={}",
            self.kind.key(),
            encode_catalog_component(&self.name)
        )
    }

    /// Check the exact original spelling, not just deserialized fields.
    /// Additional/unknown parameters, sorting and cursor aliases never index.
    pub fn matches_path(&self, path_and_query: &str) -> bool {
        self.path() == path_and_query
    }
}

pub fn encode_catalog_component(value: &str) -> String {
    use std::fmt::Write as _;
    let mut result = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            result.push(char::from(byte));
        } else {
            write!(result, "%{byte:02X}").expect("String");
        }
    }
    result
}

/// SEO-04 preparation: only a trusted server configuration may supply this
/// origin. Never construct it from Host or X-Forwarded-Host request headers.
/// No HTTP metadata or indexability is activated by this type.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrustedSeoOrigin(String);

impl TrustedSeoOrigin {
    pub fn from_config(value: &str) -> Option<Self> {
        let authority = value.strip_prefix("https://")?;
        let authority = authority.strip_suffix('/').unwrap_or(authority);
        if authority.is_empty()
            || authority.len() > 253
            || !authority.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'.' || byte == b'-'
            })
        {
            return None;
        }
        let labels: Vec<_> = authority.split('.').collect();
        if labels.len() < 2
            || labels.iter().any(|label| {
                label.is_empty()
                    || label.len() > 63
                    || label.starts_with('-')
                    || label.ends_with('-')
            })
            || labels.last()?.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        Some(Self(format!("https://{authority}")))
    }

    pub fn book_url(&self, book: BookUrl) -> String {
        format!("{}{}", self.0, book.path())
    }

    pub fn chapter_url(&self, chapter: ChapterUrl) -> String {
        format!("{}{}", self.0, chapter.path())
    }

    pub fn catalog_topic_url(&self, topic: &CatalogTopic) -> String {
        format!("{}{}", self.0, topic.path())
    }
}

#[cfg(test)]
mod topic_tests {
    use super::*;

    #[test]
    fn exact_topic_identity_reuses_catalog_normalization_and_encoding() {
        let topic =
            CatalogTopic::new(CatalogTopicKind::Fandom, "  Marvel / МАРВЕЛ & Co  ").unwrap();
        assert_eq!(topic.name(), "marvel / марвел & co");
        let path = "/catalog?fandom=marvel%20%2F%20%D0%BC%D0%B0%D1%80%D0%B2%D0%B5%D0%BB%20%26%20co";
        assert!(topic.matches_path(path));
        assert!(!topic.matches_path(&format!("{path}&sort=oldest")));
        assert!(!topic.matches_path(&format!("{path}&unknown=1")));
        assert!(!topic.matches_path(&path.replace("%20", "+")));
        assert!(!topic.matches_path(&path.replace("%2F", "%2f")));
        let origin = TrustedSeoOrigin::from_config("https://pandaolate.ru").unwrap();
        assert_eq!(
            origin.catalog_topic_url(&topic),
            format!("https://pandaolate.ru{path}")
        );
        assert!(CatalogTopic::from_facets(Some("фэнтези"), Some("система"), None).is_none());
        assert!(CatalogTopic::from_facets(None, None, None).is_none());
        for value in ["", "a,b", "a\nb"] {
            assert!(CatalogTopic::new(CatalogTopicKind::Tag, value).is_none());
        }
    }
}
