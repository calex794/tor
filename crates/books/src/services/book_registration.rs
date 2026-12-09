//! S019: canonical source identity and metadata for a manually registered book.
use crate::services::authoring::{valid_command_key, AuthorError, NewBook};
use crate::services::book_delayed_schedule::parse_publication_times;
use axum::http::Uri;
use sha2::{Digest, Sha256};
use std::net::IpAddr;
use tor_contracts::guest_reading::GuestReadingPolicy;

pub struct RegistrationFields<'a> {
    pub source_url: &'a str,
    pub original_title: &'a str,
    pub original_language: &'a str,
    pub release_year: &'a str,
    pub project_status: &'a str,
    pub catalog_section: &'a str,
    pub alt_titles: [&'a str; 3],
}

/// Initial book settings are part of the same create command, not extra writes.
#[derive(Debug, Default)]
pub struct CreationSettings {
    pub team_id: Option<i64>,
    pub schedule: Option<CreationSchedule>,
    pub guest_reading: GuestReadingPolicy,
    pub project: ProjectDetails,
    pub related_book_ids: Vec<i64>,
    pub chapter_price_override_minor: Option<i64>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ProjectDetails {
    vk_url: String,
    telegram_url: String,
    comment: String,
}

impl ProjectDetails {
    pub fn parse(vk_url: &str, telegram_url: &str, comment: &str) -> Result<Self, AuthorError> {
        let comment = comment.trim().replace("\r\n", "\n");
        if comment.chars().count() > 500
            || comment
                .chars()
                .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t'))
        {
            return Err(AuthorError::Invalid);
        }
        Ok(Self {
            vk_url: project_link(vk_url, &["vk.com", "vk.ru"])?,
            telegram_url: project_link(telegram_url, &["t.me", "telegram.me"])?,
            comment,
        })
    }

    pub fn values(&self) -> [&str; 3] {
        [&self.vk_url, &self.telegram_url, &self.comment]
    }

    pub fn is_empty(&self) -> bool {
        self.values().iter().all(|value| value.is_empty())
    }
}

fn project_link(raw: &str, allowed_hosts: &[&str]) -> Result<String, AuthorError> {
    if raw.trim().is_empty() {
        return Ok(String::new());
    }
    let url = normalized_source_url(raw)?;
    let uri: Uri = url.parse().map_err(|_| AuthorError::Invalid)?;
    if url.len() > 512
        || uri.path() == "/"
        || !uri.host().is_some_and(|host| allowed_hosts.contains(&host))
    {
        return Err(AuthorError::Invalid);
    }
    Ok(url)
}

#[derive(Debug)]
pub struct CreationSchedule {
    pub enabled: bool,
    pub interval_days: i32,
    pub publication_times: Vec<String>,
}

pub const MAX_CREATION_RELATED_BOOKS: usize = 20;

/// Explicit IDs, not inferred matches. Sorted IDs canonicalize command replay.
pub fn parse_related_book_ids(raw: &str) -> Result<Vec<i64>, AuthorError> {
    if raw.len() > 420 {
        return Err(AuthorError::Invalid);
    }
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut ids = Vec::new();
    for token in raw.split(',') {
        let token = token.trim();
        if token.is_empty() || token.len() > 19 || !token.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err(AuthorError::Invalid);
        }
        let id = token.parse::<i64>().map_err(|_| AuthorError::Invalid)?;
        if id <= 0 || ids.contains(&id) || ids.len() >= MAX_CREATION_RELATED_BOOKS {
            return Err(AuthorError::Invalid);
        }
        ids.push(id);
    }
    ids.sort_unstable();
    Ok(ids)
}

impl CreationSettings {
    pub fn validate(&self) -> Result<(), AuthorError> {
        if self.team_id.is_some_and(|id| id <= 0) {
            return Err(AuthorError::Invalid);
        }
        if self.related_book_ids.len() > MAX_CREATION_RELATED_BOOKS
            || self.related_book_ids.iter().any(|&id| id <= 0)
            || self
                .related_book_ids
                .windows(2)
                .any(|pair| pair[0] >= pair[1])
        {
            return Err(AuthorError::Invalid);
        }
        super::chapter_price_defaults::validate_override(self.chapter_price_override_minor)?;
        if let Some(schedule) = &self.schedule {
            if !(1..=3650).contains(&schedule.interval_days) {
                return Err(AuthorError::Invalid);
            }
            parse_publication_times(&schedule.publication_times)?;
        }
        Ok(())
    }
}

/// The command key prevents double submission, not duplicate source works.
/// Manual originals without a source URL are additionally guarded by title claims.
pub fn source_identity(
    source_url: &str,
    actor: i64,
    command_key: &str,
) -> Result<String, AuthorError> {
    if actor <= 0 || !valid_command_key(command_key) {
        return Err(AuthorError::Invalid);
    }
    if source_url.trim().is_empty() {
        return Ok(format!("manual:{actor}:{command_key}"));
    }
    let canonical = normalized_source_url(source_url)?;
    let digest = Sha256::digest(canonical.as_bytes());
    Ok(format!("url:{digest:x}"))
}

/// Compare links from any accepted site under the same rules. A path and
/// query can select different works; neither is discarded or translated.
pub fn normalized_source_url(raw_url: &str) -> Result<String, AuthorError> {
    let source_url = raw_url.trim();
    if source_url.is_empty()
        || source_url.len() > 512
        || source_url.contains('#')
        || source_url
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace() || ch == '\\')
    {
        return Err(AuthorError::Invalid);
    }
    let uri: Uri = source_url.parse().map_err(|_| AuthorError::Invalid)?;
    let scheme = uri.scheme_str().ok_or(AuthorError::Invalid)?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return Err(AuthorError::Invalid);
    }
    let authority = uri.authority().ok_or(AuthorError::Invalid)?;
    let host = authority.host().trim_end_matches('.').to_ascii_lowercase();
    if authority.as_str().contains('@')
        || !host.contains('.')
        || host.ends_with(".local")
        || host.parse::<IpAddr>().is_ok()
        || !host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-')
    {
        return Err(AuthorError::Invalid);
    }
    let port = authority.port_u16();
    if port.is_some_and(|value| value != 80 && value != 443) {
        return Err(AuthorError::Invalid);
    }
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let path = uri.path().trim_end_matches('/');
    let path = if path.is_empty() { "/" } else { path };
    let query = uri
        .query()
        .map(|value| format!("?{value}"))
        .unwrap_or_default();
    Ok(format!("https://{host}{path}{query}"))
}

/// Match exact title aliases after case, punctuation, spacing and ё/е cleanup.
pub fn normalized_title(value: &str) -> String {
    let mut normalized = String::new();
    for ch in value.trim().to_lowercase().chars() {
        if ch.is_alphanumeric() {
            normalized.push(if ch == 'ё' { 'е' } else { ch });
        } else if !normalized.is_empty() && !normalized.ends_with(' ') {
            normalized.push(' ');
        }
    }
    normalized.trim_end().to_owned()
}

pub fn registration_titles(book: &NewBook) -> Result<Vec<String>, AuthorError> {
    let mut titles = Vec::new();
    for title in std::iter::once(&book.title)
        .chain(std::iter::once(&book.original_title))
        .chain(book.alt_titles.iter())
    {
        if title.is_empty() {
            continue;
        }
        let normalized = normalized_title(title);
        if normalized.is_empty() {
            return Err(AuthorError::Invalid);
        }
        if !titles.contains(&normalized) {
            titles.push(normalized);
        }
    }
    Ok(titles)
}

/// A user can attach translation/mirror links without treating them as the
/// original work. A URL's identity is exact or provider-specific, never fuzzy.
pub fn with_extra_source_links(
    mut book: NewBook,
    raw_links: [&str; 2],
) -> Result<NewBook, AuthorError> {
    let mut seen = Vec::new();
    if !book.source_url.is_empty() {
        seen.push(source_identity(&book.source_url, 1, &book.command_key)?);
    }
    for raw in raw_links {
        let url = raw.trim();
        if url.is_empty() {
            continue;
        }
        let identity = source_identity(url, 1, &book.command_key)?;
        if seen.contains(&identity) {
            continue;
        }
        seen.push(identity);
        book.extra_source_urls.push(url.to_owned());
    }
    Ok(book)
}

/// Primary and additional source links must make the same atomic claims.
pub fn registration_link_claims(book: &NewBook) -> Result<Vec<(String, String)>, AuthorError> {
    if book.extra_source_urls.len() > 2 {
        return Err(AuthorError::Invalid);
    }
    let mut claims: Vec<(String, String)> = Vec::new();
    for raw in std::iter::once(&book.source_url).chain(book.extra_source_urls.iter()) {
        if raw.is_empty() {
            continue;
        }
        let identity = source_identity(raw, 1, &book.command_key)?;
        if claims.iter().all(|(existing, _)| existing != &identity) {
            claims.push((identity, raw.to_owned()));
        }
    }
    Ok(claims)
}

/// Validate at most three owner-edited links (original plus two mirrors).
/// This reuses registration's exact URL contract, without inferring matches
/// between unrelated domains or invoking any network requests.
pub fn edited_link_claims(raw_links: [&str; 3]) -> Result<Vec<(String, String)>, AuthorError> {
    let mut claims = Vec::new();
    let key = "a".repeat(43);
    for raw in raw_links {
        let url = raw.trim();
        if url.is_empty() {
            continue;
        }
        let identity = source_identity(url, 1, &key)?;
        if claims
            .iter()
            .all(|(previous, _): &(String, String)| previous != &identity)
        {
            claims.push((identity, url.to_owned()));
        }
    }
    Ok(claims)
}

pub fn with_registration_metadata(
    mut book: NewBook,
    fields: RegistrationFields<'_>,
) -> Result<NewBook, AuthorError> {
    let original_title = fields.original_title.trim();
    let original_language = fields.original_language.trim().to_ascii_lowercase();
    let source_url = fields.source_url.trim();
    let status = fields.project_status.trim();
    let catalog = fields.catalog_section.trim();
    if original_title.chars().count() > 200
        || original_title.chars().any(char::is_control)
        || original_language.len() > 32
        || (!original_language.is_empty()
            && !original_language
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c == b'-'))
        || source_url.len() > 512
        || !matches!(status, "" | "ongoing" | "completed" | "paused" | "planned")
        || (!catalog.is_empty()
            && !matches!(
                catalog,
                "novels/chinese"
                    | "novels/korean"
                    | "novels/japanese"
                    | "novels/english"
                    | "novels/original"
                    | "fanfic/translated"
            ))
    {
        return Err(AuthorError::Invalid);
    }
    let release_year = if fields.release_year.trim().is_empty() {
        None
    } else {
        let year = fields.release_year.trim();
        if year.len() != 4 || !year.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(AuthorError::Invalid);
        }
        let year: i32 = year.parse().map_err(|_| AuthorError::Invalid)?;
        if !(1000..=9999).contains(&year) {
            return Err(AuthorError::Invalid);
        }
        Some(year)
    };
    let mut alt_titles = Vec::new();
    for value in fields.alt_titles {
        let clean = value.trim();
        if clean.is_empty() {
            continue;
        }
        if clean.chars().count() > 200 || clean.chars().any(char::is_control) {
            return Err(AuthorError::Invalid);
        }
        if !alt_titles.iter().any(|previous: &String| previous == clean) {
            alt_titles.push(clean.to_owned());
        }
    }
    original_title.clone_into(&mut book.original_title);
    book.original_language = original_language;
    source_url.clone_into(&mut book.source_url);
    book.release_year = release_year;
    status.clone_into(&mut book.project_status);
    catalog.clone_into(&mut book.catalog_section);
    book.alt_titles = alt_titles;
    registration_titles(&book)?;
    Ok(book)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::authoring::new_book;

    const KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    fn related_creation_selection_is_bounded_and_canonical() {
        assert_eq!(parse_related_book_ids(" 17, 3, 10 ").unwrap(), [3, 10, 17]);
        assert!(parse_related_book_ids("").unwrap().is_empty());
        for invalid in ["0", "-1", "3,3", "3,", "3,+4", "9223372036854775808"] {
            assert_eq!(parse_related_book_ids(invalid), Err(AuthorError::Invalid));
        }
        let too_many = (1..=21)
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(parse_related_book_ids(&too_many), Err(AuthorError::Invalid));
        let settings = CreationSettings {
            related_book_ids: vec![3, 2],
            ..CreationSettings::default()
        };
        assert_eq!(settings.validate(), Err(AuthorError::Invalid));
    }

    #[test]
    fn project_details_accept_platform_links_and_normalize_multiline_comments() {
        let project = ProjectDetails::parse(
            "http://www.VK.com/club1/",
            "https://t.me/+project_invite",
            "Строка 1\r\nСтрока 2",
        )
        .unwrap();
        assert_eq!(
            project.values(),
            [
                "https://vk.com/club1",
                "https://t.me/+project_invite",
                "Строка 1\nСтрока 2",
            ]
        );
        assert!(ProjectDetails::parse("", "", "").unwrap().is_empty());
        for invalid in [
            "https://vk.com/",
            "https://vk.com@other.test/club1",
            "https://vk.com.other.test/club1",
            "javascript:alert(1)",
        ] {
            assert_eq!(
                ProjectDetails::parse(invalid, "", ""),
                Err(AuthorError::Invalid)
            );
        }
        assert_eq!(
            ProjectDetails::parse("", "https://vk.com/club1", ""),
            Err(AuthorError::Invalid)
        );
        assert_eq!(
            ProjectDetails::parse("", "", &"я".repeat(501)),
            Err(AuthorError::Invalid)
        );
        assert_eq!(
            ProjectDetails::parse("", "", "Строка\0текст"),
            Err(AuthorError::Invalid)
        );
    }

    #[test]
    fn b_02_source_identity_uses_work_not_form_token() {
        let a = source_identity("https://www.Example.org/Book/10/", 5, KEY).unwrap();
        let b = source_identity("http://example.org/Book/10", 9, &"b".repeat(43)).unwrap();
        assert_eq!(a, b, "one work, regardless of owner or command key");
        assert_ne!(
            a,
            source_identity("https://example.org/Book/11", 5, KEY).unwrap()
        );
        assert_ne!(
            source_identity("", 5, KEY).unwrap(),
            source_identity("", 6, KEY).unwrap()
        );
        for invalid in [
            "file:///etc/passwd",
            "/book/1",
            "https://127.0.0.1/a",
            "https://user@example.org/a",
            "https://example.org:8080/a",
            "https://example.org/a#fragment",
        ] {
            assert!(source_identity(invalid, 5, KEY).is_err(), "{invalid}");
        }
    }

    #[test]
    fn s019_provider_neutral_url_identity_preserves_meaningful_parts() {
        for (left, right) in [
            (
                "http://www.qidian.com/book/268849/",
                "https://qidian.com/book/268849",
            ),
            (
                "https://www.example.org/story/12?chapter=1",
                "http://example.org/story/12/?chapter=1",
            ),
            (
                "http://tl.rulate.ru/book/268849",
                "https://tl.rulate.ru/book/268849/",
            ),
        ] {
            assert_eq!(
                normalized_source_url(left).unwrap(),
                normalized_source_url(right).unwrap()
            );
            assert_eq!(
                source_identity(left, 5, KEY).unwrap(),
                source_identity(right, 6, &"b".repeat(43)).unwrap()
            );
        }
        for (left, right) in [
            (
                "https://tl.rulate.ru/book/268849",
                "https://rulate.ru/book/268849",
            ),
            (
                "https://example.org/story?chapter=1",
                "https://example.org/story?chapter=2",
            ),
            (
                "https://qidian.com/book/268849",
                "https://qidian.com/book/268850",
            ),
        ] {
            assert_ne!(
                source_identity(left, 5, KEY).unwrap(),
                source_identity(right, 5, KEY).unwrap()
            );
        }
    }

    #[test]
    fn s019_extra_links_accept_any_safe_host_without_conflating_originals() {
        let book = new_book("manual:7:test", "ru", "Книга", KEY).unwrap();
        let book = with_extra_source_links(
            book,
            [
                "https://example.cn/novel/abc",
                "https://tl.rulate.ru/book/268849",
            ],
        )
        .unwrap();
        let links = registration_link_claims(&book).unwrap();
        assert_eq!(links.len(), 2);
        assert_ne!(links[0].0, links[1].0);
        assert_eq!(book.extra_source_urls.len(), 2);

        let original = "https://example.cn/novel/abc";
        let book = new_book("manual:7:test", "ru", "Книга", KEY).unwrap();
        let book = with_extra_source_links(book, [original, original]).unwrap();
        assert_eq!(registration_link_claims(&book).unwrap().len(), 1);

        let book = new_book("manual:7:test", "ru", "Книга", KEY).unwrap();
        assert!(with_extra_source_links(book, ["javascript:alert(1)", ""]).is_err());
    }

    #[test]
    fn s019_owner_link_edits_validate_and_deduplicate() {
        let old = "https://original.example.cn/novel/23";
        let rulate = "https://tl.rulate.ru/book/268849";
        let claims =
            edited_link_claims([old, rulate, "http://www.tl.rulate.ru/book/268849/"]).unwrap();
        assert_eq!(claims.len(), 2, "only normalized URL aliases collapse");
        assert_eq!(
            edited_link_claims([old, rulate, "http://rulate.ru/book/000268849?ref=other"])
                .unwrap()
                .len(),
            3,
            "distinct URL paths, hosts and queries are not presumed equivalent"
        );
        assert!(claims.iter().any(|(_, url)| url == old));
        assert!(edited_link_claims(["", "", ""]).unwrap().is_empty());
        for invalid in [
            "javascript:alert(1)",
            "https://127.0.0.1/private",
            "https://user@example.org/private",
            "https://example.org:8080/book",
        ] {
            assert!(edited_link_claims([invalid, "", ""]).is_err(), "{invalid}");
        }
    }

    #[test]
    fn b_02_aliases_normalize_without_duplicate_claims() {
        let book = new_book("manual:5:key", "ru", "Ёж — и кот", KEY).unwrap();
        let book = with_registration_metadata(
            book,
            RegistrationFields {
                source_url: "",
                original_title: "Еж и кот",
                original_language: "zh",
                release_year: "2023",
                project_status: "ongoing",
                catalog_section: "novels/chinese",
                alt_titles: ["ЕЖ, И КОТ", "Другой заголовок", ""],
            },
        )
        .unwrap();
        assert_eq!(registration_titles(&book).unwrap().len(), 2);
        assert_eq!(book.release_year, Some(2023));
        assert_eq!(normalized_title(" Ёж — и   кот "), "еж и кот");
    }

    #[test]
    fn b_02_rejects_invalid_registration_metadata() {
        let book = new_book("manual:5:key", "ru", "Название", KEY).unwrap();
        assert!(with_registration_metadata(
            book,
            RegistrationFields {
                source_url: "",
                original_title: "",
                original_language: "zh",
                release_year: "999",
                project_status: "ongoing",
                catalog_section: "novels/chinese",
                alt_titles: ["", "", ""],
            }
        )
        .is_err());
    }
}
