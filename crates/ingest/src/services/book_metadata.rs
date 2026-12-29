//! S019 metadata-only preview. No network, persistence, HTML rendering or chapter import.
use serde_json::Value;

mod card;
mod html;
mod plain;

pub const MAX_HTML_BYTES: usize = 8 * 1024 * 1024;
const MAX_URL_BYTES: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetadataError {
    InvalidUrl,
    TooLarge,
    MissingCard,
    InvalidCard,
    AmbiguousCard,
}

/// Only an explicit positive Rulate book ID can enter the adapter.
/// The original user URL is never a request target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RulateBookRef(i64);

impl RulateBookRef {
    pub fn parse(raw: &str) -> Result<Self, MetadataError> {
        let path = rulate_path(raw)?;
        let path = path.split(['?', '#']).next().unwrap_or("");
        let digits = path
            .strip_prefix("/book/")
            .ok_or(MetadataError::InvalidUrl)?;
        let digits = digits.strip_suffix('/').unwrap_or(digits);
        if digits.is_empty()
            || digits.starts_with('0')
            || !digits.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err(MetadataError::InvalidUrl);
        }
        let id = digits
            .parse::<i64>()
            .map_err(|_| MetadataError::InvalidUrl)?;
        Ok(Self(id))
    }

    pub fn canonical_url(self) -> String {
        format!("https://tl.rulate.ru/book/{}", self.0)
    }
}

fn rulate_path(raw: &str) -> Result<&str, MetadataError> {
    if raw.len() > MAX_URL_BYTES
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
        || raw.contains('\\')
    {
        return Err(MetadataError::InvalidUrl);
    }
    let (scheme, rest) = raw.split_once("://").ok_or(MetadataError::InvalidUrl)?;
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return Err(MetadataError::InvalidUrl);
    }
    let (host, _) = rest.split_once('/').ok_or(MetadataError::InvalidUrl)?;
    if ![
        "tl.rulate.ru",
        "rulate.ru",
        "www.rulate.ru",
        "www.tl.rulate.ru",
    ]
    .iter()
    .any(|allowed| host.eq_ignore_ascii_case(allowed))
    {
        return Err(MetadataError::InvalidUrl);
    }
    Ok(&rest[host.len()..])
}

/// Candidates, not approved TOR taxonomy or persisted book fields.
/// The description in Rulate JSON-LD is often shortened; never treat it as the full synopsis.
/// A cover URL is a candidate for a subsequent separately validated media fetch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookMetadataPreview {
    pub translation_url: String,
    pub title: String,
    pub alternate_title: Option<String>,
    pub target_language: Option<String>,
    pub description_excerpt: Option<String>,
    /// Full cleaned synopsis, distinct from the optional JSON-LD excerpt.
    pub description: Option<String>,
    pub genre_candidates: Vec<String>,
    pub tag_candidates: Vec<String>,
    pub fandom_candidates: Vec<String>,
    /// False means the structured HTML taxonomy block was not available.
    pub html_taxonomy_available: bool,
    pub cover_url: Option<String>,
}

fn matching_book(book: RulateBookRef, page: &str) -> Result<Value, MetadataError> {
    if page.len() > MAX_HTML_BYTES {
        return Err(MetadataError::TooLarge);
    }
    let mut matched = None;
    for raw in html::json_ld_scripts(page)? {
        let Ok(value) = serde_json::from_str::<Value>(raw) else {
            // An unrelated malformed analytics/FAQ script is not a Book.
            continue;
        };
        if value.get("@type").and_then(Value::as_str) != Some("Book") {
            continue;
        }
        if value.get("@context").and_then(Value::as_str) != Some("https://schema.org") {
            return Err(MetadataError::InvalidCard);
        }
        let url = value
            .get("url")
            .and_then(Value::as_str)
            .ok_or(MetadataError::InvalidCard)?;
        if RulateBookRef::parse(url).ok() != Some(book) {
            return Err(MetadataError::InvalidCard);
        }
        if matched.is_some() {
            return Err(MetadataError::AmbiguousCard);
        }
        matched = Some(value);
    }
    matched.ok_or(MetadataError::MissingCard)
}

pub fn parse_rulate_card(
    book: RulateBookRef,
    page: &str,
) -> Result<BookMetadataPreview, MetadataError> {
    let value = matching_book(book, page)?;
    let mut preview = metadata(book, &value)?;
    let fields = card::extract(page)?;
    preview.description = fields.description;
    if let Some(taxonomy) = fields.taxonomy {
        preview.genre_candidates = taxonomy.genres;
        preview.tag_candidates = taxonomy.tags;
        preview.fandom_candidates = taxonomy.fandoms;
        preview.html_taxonomy_available = true;
    }
    Ok(preview)
}

/// An explicit cover import needs a unique matching Book identity and a safe
/// image reference, not a valid synopsis, title or complete taxonomy block.
pub fn parse_rulate_cover(
    book: RulateBookRef,
    page: &str,
) -> Result<Option<String>, MetadataError> {
    let value = matching_book(book, page)?;
    Ok(image_candidate(value.get("image")))
}

fn image_candidate(value: Option<&Value>) -> Option<String> {
    let value = value?;
    let value = match value {
        Value::Array(values) if values.len() == 1 => &values[0],
        _ => value,
    };
    let raw = match value {
        Value::String(url) => url.as_str(),
        Value::Object(object) => {
            let url = object.get("url").and_then(Value::as_str);
            let content = object.get("contentUrl").and_then(Value::as_str);
            match (url, content) {
                (Some(a), Some(b)) if a != b => return None,
                (Some(url), _) | (_, Some(url)) => url,
                _ => return None,
            }
        }
        _ => return None,
    };
    cover(raw)
}

fn metadata(book: RulateBookRef, value: &Value) -> Result<BookMetadataPreview, MetadataError> {
    let title = text(value.get("name"), 200, false).ok_or(MetadataError::InvalidCard)?;
    let alternate_title = text(value.get("alternateName"), 200, false);
    let target_language =
        text(value.get("inLanguage"), 32, false).filter(|language| language == "ru");
    let description_excerpt = text(value.get("description"), 4000, true);
    let mut genre_candidates = Vec::new();
    if let Some(genres) = value.get("genre").and_then(Value::as_array) {
        if genres.len() > card::MAX_TERMS {
            return Err(MetadataError::TooLarge);
        }
        for genre in genres {
            if let Some(candidate) = text(Some(genre), card::MAX_LABEL_CHARS, false) {
                card::add_candidate(&mut genre_candidates, candidate)?;
            }
        }
    }
    Ok(BookMetadataPreview {
        translation_url: book.canonical_url(),
        title,
        alternate_title,
        target_language,
        description_excerpt,
        description: None,
        genre_candidates,
        tag_candidates: Vec::new(),
        fandom_candidates: Vec::new(),
        html_taxonomy_available: false,
        cover_url: image_candidate(value.get("image")),
    })
}

fn text(value: Option<&Value>, max: usize, multiline: bool) -> Option<String> {
    let raw = value?.as_str()?.trim();
    if raw.is_empty()
        || raw.chars().count() > max
        || raw
            .chars()
            .any(|c| c.is_control() && !(multiline && matches!(c, '\n' | '\r' | '\t')))
    {
        return None;
    }
    // A JSON string is never HTML. Consumers must use escaped text/value,
    // not innerHTML, and the canonical TOR form still validates every field.
    Some(raw.to_owned())
}

fn cover(raw: &str) -> Option<String> {
    if raw.len() > MAX_URL_BYTES {
        return None;
    }
    let path = if raw.starts_with("/i/book/") {
        raw
    } else {
        rulate_path(raw).ok()?
    };
    let relative = path.strip_prefix("/i/book/")?;
    let mut parts = relative.split('/');
    let year = parts.next()?;
    let month = parts.next()?;
    let file = parts.next()?;
    if parts.next().is_some()
        || year.is_empty()
        || month.is_empty()
        || !year.bytes().all(|b| b.is_ascii_digit())
        || !month.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let (stem, extension) = file.rsplit_once('.')?;
    if stem.is_empty()
        || !stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        || !["jpg", "jpeg", "png", "webp"]
            .iter()
            .any(|allowed| extension.eq_ignore_ascii_case(allowed))
    {
        return None;
    }
    Some(format!("https://tl.rulate.ru{path}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const FIXTURE: &str = include_str!("../../tests/fixtures/rulate_book_metadata.html");

    fn reference() -> RulateBookRef {
        RulateBookRef::parse("https://tl.rulate.ru/book/123456").unwrap()
    }

    fn document(value: &Value) -> String {
        format!(r#"<script type="application/ld+json">{value}</script>"#)
    }

    fn sample() -> Value {
        json!({
            "@context": "https://schema.org",
            "@type": "Book",
            "url": "https://tl.rulate.ru/book/123456",
            "name": "Книга",
            "image": "https://tl.rulate.ru/i/book/24/2/123.jpg"
        })
    }

    #[test]
    fn canonicalizes_only_supported_book_links() {
        for input in [
            "https://tl.rulate.ru/book/123456",
            "http://rulate.ru/book/123456/",
            "https://www.rulate.ru/book/123456?ref=example#top",
            "HTTPS://TL.RULATE.RU/book/123456",
        ] {
            assert_eq!(RulateBookRef::parse(input), Ok(reference()));
        }
        for input in [
            "https://tl.rulate.ru.evil.test/book/123456",
            "https://tl.rulate.ru@localhost/book/123456",
            "https://127.0.0.1/book/123456",
            "https://tl.rulate.ru:443/book/123456",
            "https://tl.rulate.ru/book/123456/99",
            "https://tl.rulate.ru/book/0",
            "https://tl.rulate.ru/book/0123456",
            "https://tl.rulate.ru/book/9223372036854775808",
            "https://tl.rulate.ru/book/%31",
            "https://tl.rulate.ru/book/123456/../",
            "file:///etc/passwd",
            "https://tl.rulate.ru\\@example.org/book/123456",
            "https://tl.rulate.ru/book/123456\n",
        ] {
            assert_eq!(
                RulateBookRef::parse(input),
                Err(MetadataError::InvalidUrl),
                "{input}"
            );
        }
    }

    #[test]
    fn extracts_only_the_matching_book_candidate() {
        let data = parse_rulate_card(reference(), FIXTURE).unwrap();
        assert_eq!(data.translation_url, reference().canonical_url());
        assert_eq!(data.title, "Путь садовника");
        assert_eq!(data.alternate_title.as_deref(), Some("The Gardener's Path"));
        assert_eq!(data.target_language.as_deref(), Some("ru"));
        assert_eq!(data.description_excerpt.as_deref(), Some("Краткий анонс."));
        assert_eq!(
            data.description.as_deref(),
            Some("Краткий анонс.\n\nПолное описание в HTML.\nНовая строка & символ.")
        );
        assert!(data.html_taxonomy_available);
        assert_eq!(data.tag_candidates.len(), 13);
        assert_eq!(
            data.tag_candidates.last().map(String::as_str),
            Some("тег 13")
        );
        assert_eq!(
            data.fandom_candidates,
            vec![
                "Marvel / Вселенная Марвел".to_owned(),
                "DC Universe".to_owned(),
                "SCP / Фонд SCP".to_owned(),
            ]
        );
        assert_eq!(
            data.genre_candidates,
            vec!["фэнтези".to_owned(), "приключения".to_owned()]
        );
        assert_eq!(
            data.cover_url.as_deref(),
            Some("https://tl.rulate.ru/i/book/24/2/123.jpg")
        );
    }

    #[test]
    fn refuses_wrong_or_ambiguous_book_and_missing_title() {
        let mut value = sample();
        value["url"] = json!("https://tl.rulate.ru/book/123457");
        assert_eq!(
            parse_rulate_card(reference(), &document(&value)),
            Err(MetadataError::InvalidCard)
        );
        let html = format!("{}{}", document(&sample()), document(&sample()));
        assert_eq!(
            parse_rulate_card(reference(), &html),
            Err(MetadataError::AmbiguousCard)
        );
        let mut value = sample();
        value["name"] = json!(" ");
        assert_eq!(
            parse_rulate_card(reference(), &document(&value)),
            Err(MetadataError::InvalidCard)
        );
        assert_eq!(
            parse_rulate_card(reference(), "<html>Login</html>"),
            Err(MetadataError::MissingCard)
        );
    }

    #[test]
    fn cover_import_does_not_depend_on_description_title_or_taxonomy() {
        let mut value = sample();
        value["name"] = json!("x".repeat(201));
        value["genre"] = json!(vec!["genre"; 129]);
        assert_eq!(
            parse_rulate_card(reference(), &document(&value)),
            Err(MetadataError::InvalidCard)
        );
        assert_eq!(
            parse_rulate_cover(reference(), &document(&value))
                .unwrap()
                .as_deref(),
            Some("https://tl.rulate.ru/i/book/24/2/123.jpg")
        );
        value["url"] = json!("https://tl.rulate.ru/book/123457");
        assert_eq!(
            parse_rulate_cover(reference(), &document(&value)),
            Err(MetadataError::InvalidCard)
        );
        let both = format!("{}{}", document(&sample()), document(&sample()));
        assert_eq!(
            parse_rulate_cover(reference(), &both),
            Err(MetadataError::AmbiguousCard)
        );
    }

    #[test]
    fn cover_candidates_accept_only_one_safe_canonical_raster_reference() {
        let mut value = sample();
        let expected = "https://tl.rulate.ru/i/book/24/2/123.jpg";
        for image in [
            json!("/i/book/24/2/123.jpg"),
            json!({"@type": "ImageObject", "contentUrl": expected}),
            json!([expected]),
        ] {
            value["image"] = image;
            assert_eq!(
                parse_rulate_cover(reference(), &document(&value))
                    .unwrap()
                    .as_deref(),
                Some(expected)
            );
        }
        for image in [
            json!({"url": expected, "contentUrl": "https://other.invalid/i/book/24/2/123.jpg"}),
            json!([expected, "https://tl.rulate.ru/i/book/24/2/124.jpg"]),
            json!({"url": "https://127.0.0.1/i/book/24/2/123.jpg"}),
            json!("/i/book/24/2/123.jpg?next=https://example.invalid"),
            json!("/i/book/24/2/../123.jpg"),
        ] {
            value["image"] = image;
            assert_eq!(parse_rulate_cover(reference(), &document(&value)), Ok(None));
        }
    }

    #[test]
    fn rejects_external_cover_and_leaves_unknown_fields_absent() {
        for image in [
            "http://127.0.0.1/i/book/24/2/123.jpg",
            "https://tl.rulate.ru/i/book/24/2/../123.jpg",
            "https://tl.rulate.ru/i/book/24/2/123.jpg?next=http://localhost",
            "https://tl.rulate.ru/i/book/24/2/123.svg",
            "https://tl.rulate.ru/i/book/24/2/%2e%2e.jpg",
        ] {
            let mut value = sample();
            value["image"] = json!(image);
            let result = parse_rulate_card(reference(), &document(&value)).unwrap();
            assert!(result.cover_url.is_none(), "{image}");
            assert!(result.alternate_title.is_none());
            assert!(result.description_excerpt.is_none());
            assert!(result.genre_candidates.is_empty());
            assert!(result.description.is_none());
            assert!(result.tag_candidates.is_empty());
            assert!(result.fandom_candidates.is_empty());
            assert!(!result.html_taxonomy_available);
        }
    }

    #[test]
    fn rejects_oversized_document_and_ignores_fake_scripts() {
        let huge = "x".repeat(MAX_HTML_BYTES + 1);
        assert_eq!(
            parse_rulate_card(reference(), &huge),
            Err(MetadataError::TooLarge)
        );
        let script = document(&sample());
        for wrapped in [
            format!("<!--{script}-->"),
            format!("<textarea>{script}</textarea>"),
            format!("<template>{script}</template>"),
            format!("<div title='{script}'>nothing</div>"),
        ] {
            assert_eq!(
                parse_rulate_card(reference(), &wrapped),
                Err(MetadataError::MissingCard)
            );
        }
    }
}
