//! Canonical IndexNow URL identities. No user-provided origin or private route.
use super::seo_urls::{BookUrl, CatalogTopic, ChapterUrl, TrustedSeoOrigin};
use std::collections::BTreeSet;

pub const MAX_BATCH: usize = 500;
const MAX_NUMERIC_ID: u64 = 100_000_000;

/// Runtime scope must be derived by H from the actual public SEO mode.
/// A chapter generation is the reviewed active generation, not a pending one.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct IndexNowScope {
    books: bool,
    chapter_generation: Option<i64>,
    topics: bool,
}

impl IndexNowScope {
    pub fn new(books: bool, chapter_generation: Option<i64>, topics: bool) -> Option<Self> {
        if (!books && (chapter_generation.is_some() || topics))
            || chapter_generation.is_some_and(|generation| generation <= 0)
        {
            return None;
        }
        Some(Self {
            books,
            chapter_generation,
            topics,
        })
    }

    pub const fn books_enabled(self) -> bool {
        self.books
    }

    pub const fn chapter_generation(self) -> Option<i64> {
        self.chapter_generation
    }

    pub const fn topics_enabled(self) -> bool {
        self.topics
    }

    pub fn allows(self, path: &IndexNowPath) -> bool {
        let path = path.as_str();
        (self.books && path.starts_with("/books/"))
            || (self.chapter_generation.is_some() && path.starts_with("/reader/"))
            || (self.topics && path.starts_with("/catalog?"))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IndexNowResponse {
    Accepted,
    KeyPending,
    KeyUnavailable,
    RetryAfter { seconds: u64, status: Option<u16> },
    Rejected(u16),
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct IndexNowPath(String);

impl IndexNowPath {
    pub fn parse(path: &str) -> Option<Self> {
        let numeric = BookUrl::from_exact_path(path)
            .map(BookUrl::id)
            .or_else(|| ChapterUrl::from_exact_path(path).map(ChapterUrl::id));
        if numeric.is_some_and(|id| id <= MAX_NUMERIC_ID)
            || CatalogTopic::from_exact_path(path).is_some()
        {
            Some(Self(path.to_owned()))
        } else {
            None
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

pub(crate) fn valid_key(key: &str) -> bool {
    (8..=128).contains(&key.len())
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

pub(crate) fn key_location(origin: &TrustedSeoOrigin, key: &str) -> Option<String> {
    if !valid_key(key) {
        return None;
    }
    let example = origin.book_url(BookUrl::from_id(1)?);
    let base = example.strip_suffix("/books/1")?;
    Some(format!("{base}/{key}.txt"))
}

pub(crate) fn payload(
    origin: &TrustedSeoOrigin,
    key: &str,
    paths: &[IndexNowPath],
) -> Option<serde_json::Value> {
    if !valid_key(key) || paths.is_empty() || paths.len() > MAX_BATCH {
        return None;
    }
    let example = origin.book_url(BookUrl::from_id(1)?);
    let base = example.strip_suffix("/books/1")?;
    let host = base.strip_prefix("https://")?;
    let urls: BTreeSet<_> = paths
        .iter()
        .map(|path| format!("{base}{}", path.as_str()))
        .collect();
    Some(serde_json::json!({
        "host": host,
        "key": key,
        "keyLocation": key_location(origin, key)?,
        "urlList": urls,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_public_identity_only_and_fixed_origin() {
        for path in [
            "/reader/01",
            "/reader/1?x=1",
            "/reader/100000001",
            "/api/v1/books/1",
            "/me/books/1",
            "/catalog?q=secret",
            "/catalog?tag=one&sort=oldest",
            "//evil.example/reader/1",
            "https://evil.example/reader/1",
        ] {
            assert!(IndexNowPath::parse(path).is_none(), "{path}");
        }
        let book = IndexNowPath::parse("/books/42").unwrap();
        let chapter = IndexNowPath::parse("/reader/42").unwrap();
        let topic = IndexNowPath::parse("/catalog?genre=fantasy").unwrap();
        let origin = TrustedSeoOrigin::from_config("https://pandaolate.ru").unwrap();
        let body = payload(
            &origin,
            "fixture-key-42",
            &[book.clone(), chapter, topic, book],
        )
        .unwrap();
        assert_eq!(body["host"], "pandaolate.ru");
        assert_eq!(
            body["keyLocation"],
            "https://pandaolate.ru/fixture-key-42.txt"
        );
        assert_eq!(body["urlList"].as_array().unwrap().len(), 3);
        assert!(payload(&origin, "bad/key", &[]).is_none());
        assert!(payload(
            &origin,
            "fixture-key-42",
            &vec![IndexNowPath::parse("/books/1").unwrap(); MAX_BATCH + 1]
        )
        .is_none());
    }
}
