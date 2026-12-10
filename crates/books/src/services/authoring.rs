//! Validation and outputs for the first authenticated author journey.
#![forbid(unsafe_code)]
use super::book_registration::CreationSettings;
use crate::domain::BookKey;
use std::{error::Error, fmt};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum AuthorError {
    Invalid,
    Forbidden,
    Missing,
    Conflict,
    Unavailable,
}
impl fmt::Display for AuthorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
impl Error for AuthorError {}

pub fn valid_command_key(key: &str) -> bool {
    key.len() == 43
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[derive(Debug)]
pub struct NewBook {
    pub source_identity: String,
    pub target_language: String,
    pub title: String,
    pub command_key: String,
    pub author_name: String,
    pub description: String,
    pub genres: Vec<String>,
    pub tags: Vec<String>,
    pub fandoms: Vec<String>,
    pub original_title: String,
    pub original_language: String,
    pub source_url: String,
    pub extra_source_urls: Vec<String>,
    pub release_year: Option<i32>,
    pub project_status: String,
    pub catalog_section: String,
    pub alt_titles: Vec<String>,
    pub creation_settings: CreationSettings,
}

pub fn new_book(
    source: &str,
    language: &str,
    title: &str,
    command_key: &str,
) -> Result<NewBook, AuthorError> {
    let key = BookKey::new(source, language).map_err(|_| AuthorError::Invalid)?;
    let title = title.trim();
    if key.source_identity().chars().count() > 256
        || key.target_language().len() > 32
        || key.source_identity().chars().any(char::is_control)
        || !(1..=200).contains(&title.chars().count())
        || title.chars().any(char::is_control)
        || !valid_command_key(command_key)
    {
        return Err(AuthorError::Invalid);
    }
    Ok(NewBook {
        source_identity: key.source_identity().to_owned(),
        target_language: key.target_language().to_owned(),
        title: title.to_owned(),
        command_key: command_key.to_owned(),
        author_name: String::new(),
        description: String::new(),
        genres: Vec::new(),
        tags: Vec::new(),
        fandoms: Vec::new(),
        original_title: String::new(),
        original_language: String::new(),
        source_url: String::new(),
        extra_source_urls: Vec::new(),
        release_year: None,
        project_status: String::new(),
        catalog_section: String::new(),
        alt_titles: Vec::new(),
        creation_settings: CreationSettings::default(),
    })
}

/// B owns canonical author and genre metadata; F only reads it after publication.
pub fn new_book_with_discovery(
    source: &str,
    language: &str,
    title: &str,
    command_key: &str,
    author_name: &str,
    genres: &str,
) -> Result<NewBook, AuthorError> {
    let mut book = new_book(source, language, title, command_key)?;
    let author = author_name.trim();
    if author.chars().count() > 160 || author.chars().any(char::is_control) {
        return Err(AuthorError::Invalid);
    }
    let mut labels = Vec::<String>::new();
    if !genres.trim().is_empty() {
        if genres.chars().count() > 400 {
            return Err(AuthorError::Invalid);
        }
        for item in genres.split(',') {
            if item.chars().any(char::is_control) {
                return Err(AuthorError::Invalid);
            }
            let clean = item
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            if clean.is_empty() || clean.chars().count() > 40 || clean.chars().any(char::is_control)
            {
                return Err(AuthorError::Invalid);
            }
            if !labels.contains(&clean) {
                labels.push(clean);
            }
            if labels.len() > 8 {
                return Err(AuthorError::Invalid);
            }
        }
    }
    author.clone_into(&mut book.author_name);
    book.genres = labels;
    Ok(book)
}

/// B-owned fields are grouped so creation stays within a bounded contract.
pub struct TaxonomyFields<'a> {
    pub tags: &'a str,
    pub fandoms: &'a str,
}

/// S020: existing books can change discovery metadata without replacing
/// publication, rights, financial history or their source identity.
/// Reuse the creation-time caps and canonical comma-separated labels.
pub struct DiscoveryFields<'a> {
    pub author_name: &'a str,
    pub genres: &'a str,
    pub tags: &'a str,
    pub fandoms: &'a str,
}

pub struct NormalizedDiscovery {
    pub author_name: String,
    pub genres: Vec<String>,
    pub tags: Vec<String>,
    pub fandoms: Vec<String>,
}

pub fn normalize_discovery_fields(
    fields: DiscoveryFields<'_>,
) -> Result<NormalizedDiscovery, AuthorError> {
    let author = fields.author_name.trim();
    if author.chars().count() > 160 || author.chars().any(char::is_control) {
        return Err(AuthorError::Invalid);
    }
    Ok(NormalizedDiscovery {
        author_name: author.to_owned(),
        genres: normalize_taxonomy_labels(fields.genres)?,
        tags: normalize_taxonomy_labels(fields.tags)?,
        fandoms: normalize_taxonomy_labels(fields.fandoms)?,
    })
}

/// Tags and fandoms are B-owned metadata, never generated by search.
pub fn new_book_with_taxonomy(
    source: &str,
    language: &str,
    title: &str,
    command_key: &str,
    author_name: &str,
    genres: &str,
    taxonomy: TaxonomyFields<'_>,
) -> Result<NewBook, AuthorError> {
    let mut book =
        new_book_with_discovery(source, language, title, command_key, author_name, genres)?;
    book.tags = normalize_taxonomy_labels(taxonomy.tags)?;
    book.fandoms = normalize_taxonomy_labels(taxonomy.fandoms)?;
    Ok(book)
}

/// B-owned optional description, never generated from private chapter content.
pub fn normalize_book_description(raw: &str) -> Result<String, AuthorError> {
    let clean = raw.trim().replace("\r\n", "\n").replace('\r', "\n");
    if clean.chars().count() > 4000
        || clean
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(AuthorError::Invalid);
    }
    Ok(clean)
}

pub fn with_book_description(mut book: NewBook, value: &str) -> Result<NewBook, AuthorError> {
    book.description = normalize_book_description(value)?;
    Ok(book)
}

/// Canonical, bounded labels match F's catalog faceting contract.
fn normalize_taxonomy_labels(raw: &str) -> Result<Vec<String>, AuthorError> {
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    if raw.chars().count() > 400 {
        return Err(AuthorError::Invalid);
    }
    let mut labels = Vec::<String>::new();
    for value in raw.split(',') {
        let clean = value
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        if clean.is_empty() || clean.chars().count() > 40 || value.chars().any(char::is_control) {
            return Err(AuthorError::Invalid);
        }
        if !labels.contains(&clean) {
            labels.push(clean);
        }
        if labels.len() > 8 {
            return Err(AuthorError::Invalid);
        }
    }
    Ok(labels)
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ChapterAccess {
    Free,
    Paid,
}
impl ChapterAccess {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::Paid => "paid",
        }
    }
}

#[derive(Debug)]
pub struct SaveChapter {
    pub book_id: i64,
    pub chapter_id: Option<i64>,
    pub number: i32,
    pub expected_revision: i64,
    pub title: String,
    pub body: String,
    pub access: ChapterAccess,
    pub price_amount: i64,
    pub command_key: String,
}

pub struct SaveChapterRequest<'a> {
    pub book_id: u64,
    pub chapter_id: Option<u64>,
    pub number: i32,
    pub expected_revision: i64,
    pub title: &'a str,
    pub body: &'a str,
    pub access: &'a str,
    pub price_amount: i64,
    pub command_key: &'a str,
}

pub fn save_chapter(input: SaveChapterRequest<'_>) -> Result<SaveChapter, AuthorError> {
    let book_id = i64::try_from(input.book_id).map_err(|_| AuthorError::Invalid)?;
    let chapter_id = input
        .chapter_id
        .map(|id| i64::try_from(id).map_err(|_| AuthorError::Invalid))
        .transpose()?;
    let title = input.title.trim();
    let body = input.body.replace("\r\n", "\n");
    let access = match input.access {
        "free" => ChapterAccess::Free,
        "paid" => ChapterAccess::Paid,
        _ => return Err(AuthorError::Invalid),
    };
    if book_id <= 0
        || chapter_id.is_some_and(|id| id <= 0)
        || input.number < 0
        || (chapter_id.is_some() && input.number == 0)
        || input.expected_revision < 0
        || (chapter_id.is_none() && input.expected_revision != 0)
        || !(1..=200).contains(&title.chars().count())
        || title.chars().any(char::is_control)
        || !(1..=50_000).contains(&body.chars().count())
        || body.contains('\0')
        || !valid_command_key(input.command_key)
        || match access {
            ChapterAccess::Free => input.price_amount != 0,
            ChapterAccess::Paid => input.price_amount <= 0,
        }
    {
        return Err(AuthorError::Invalid);
    }
    Ok(SaveChapter {
        book_id,
        chapter_id,
        number: input.number,
        expected_revision: input.expected_revision,
        title: title.to_owned(),
        body,
        access,
        price_amount: input.price_amount,
        command_key: input.command_key.to_owned(),
    })
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct SavedChapter {
    pub chapter_id: i64,
    pub version_id: i64,
    pub revision: i64,
}

pub struct OwnedBook {
    pub id: i64,
    pub title: String,
}

pub struct OwnedBookCard {
    pub id: i64,
    pub title: String,
    pub visibility: String,
    pub visibility_status: String,
    pub awaiting_deletion: bool,
    pub last_chapter_no: Option<i32>,
}

pub struct OwnedChapterSummary {
    pub id: i64,
    pub number: i32,
    pub title: String,
    pub access: ChapterAccess,
    pub published: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OwnedChapterCursor {
    pub number: i32,
    pub id: i64,
}

pub struct OwnedChapterPage {
    pub chapters: Vec<OwnedChapterSummary>,
    pub next: Option<OwnedChapterCursor>,
}

pub struct OwnedChapter {
    pub number: i32,
    pub title: String,
    pub body: String,
    pub access: ChapterAccess,
    pub price_amount: i64,
    pub revision: i64,
}

/// Hidden working revision of a chapter in an already published book.
pub struct PendingChapter {
    pub number: i32,
    pub title: String,
    pub body: String,
    pub revision: i64,
    pub version_id: i64,
}

#[cfg(test)]
mod tests {
    use super::*;
    const KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    fn s020_discovery_edits_reuse_creation_limits() {
        let edited = normalize_discovery_fields(DiscoveryFields {
            author_name: "  Автор  ",
            genres: "Фэнтези, фантастика, Фэнтези",
            tags: "Приключения, Магия",
            fandoms: "Наруто",
        })
        .unwrap();
        assert_eq!(edited.author_name, "Автор");
        assert_eq!(edited.genres, vec!["фэнтези", "фантастика"]);
        assert_eq!(edited.tags, vec!["приключения", "магия"]);
        assert_eq!(edited.fandoms, vec!["наруто"]);
        assert!(normalize_discovery_fields(DiscoveryFields {
            author_name: &"a".repeat(161),
            genres: "",
            tags: "",
            fandoms: ""
        })
        .is_err());
        assert!(normalize_discovery_fields(DiscoveryFields {
            author_name: "",
            genres: "",
            tags: "tag,",
            fandoms: ""
        })
        .is_err());
        assert!(normalize_discovery_fields(DiscoveryFields {
            author_name: "",
            genres: "",
            tags: "",
            fandoms: &"name,".repeat(9)
        })
        .is_err());
    }

    #[test]
    fn source_language_and_request_key_are_canonical() {
        let book = new_book("  source:123  ", "RU", "  Проба  ", KEY).unwrap();
        assert_eq!(book.target_language, "ru");
        assert_eq!(book.title, "Проба");
        assert!(new_book("source:123", "ru", "Проба", "bad").is_err());
    }

    #[test]
    fn b_01_discovery_metadata_is_bounded_and_canonical() {
        let book = new_book_with_discovery(
            "source:1",
            "ru",
            "Роман",
            KEY,
            "  Автор ",
            " Фантастика, Фэнтези,фантастика",
        )
        .unwrap();
        assert_eq!(book.author_name, "Автор");
        assert_eq!(book.genres, vec!["фантастика", "фэнтези"]);
        assert!(
            new_book_with_discovery("source:1", "ru", "Роман", KEY, "Автор", "Фэнтези,",).is_err()
        );
        assert!(
            new_book_with_discovery("source:1", "ru", "Роман", KEY, &"x".repeat(161), "",).is_err()
        );
        assert!(
            new_book_with_discovery("source:1", "ru", "Роман", KEY, "", &"genre,".repeat(9),)
                .is_err()
        );
        let legacy = new_book("source:1", "ru", "Роман", KEY).unwrap();
        assert!(legacy.author_name.is_empty());
        assert!(legacy.genres.is_empty());
    }

    #[test]
    fn b_01_tags_and_fandoms_are_canonical_and_bounded() {
        let book = new_book_with_taxonomy(
            "source:1",
            "ru",
            "Роман",
            KEY,
            "Автор",
            "Фэнтези",
            TaxonomyFields {
                tags: " Магия, Космос,магия ",
                fandoms: "Наруто, Star Wars",
            },
        )
        .unwrap();
        assert_eq!(book.tags, vec!["магия", "космос"]);
        assert_eq!(book.fandoms, vec!["наруто", "star wars"]);
        assert!(new_book_with_taxonomy(
            "source:1",
            "ru",
            "Роман",
            KEY,
            "",
            "",
            TaxonomyFields {
                tags: "a,",
                fandoms: ""
            },
        )
        .is_err());
        assert!(new_book_with_taxonomy(
            "source:1",
            "ru",
            "Роман",
            KEY,
            "",
            "",
            TaxonomyFields {
                tags: "bad\nlabel",
                fandoms: ""
            }
        )
        .is_err());
        assert!(new_book_with_taxonomy(
            "source:1",
            "ru",
            "Роман",
            KEY,
            "",
            "",
            TaxonomyFields {
                tags: "",
                fandoms: &"a,".repeat(9)
            },
        )
        .is_err());
        let legacy = new_book_with_discovery("source:1", "ru", "Роман", KEY, "", "").unwrap();
        assert!(legacy.tags.is_empty() && legacy.fandoms.is_empty());
    }

    #[test]
    fn seo02_book_description_validates_control_chars_and_size() {
        let book = new_book("source:seo", "ru", "Книга", KEY).unwrap();
        assert!(book.description.is_empty());
        let edited = with_book_description(book, "  Первая строка\r\nВторая  ").unwrap();
        assert_eq!(edited.description, "Первая строка\nВторая");
        assert!(normalize_book_description(&"Ж".repeat(4001)).is_err());
        assert!(normalize_book_description("Текст\0ошибка").is_err());
        assert_eq!(normalize_book_description("  "), Ok(String::new()));
    }

    #[test]
    fn chapter_is_published_on_save_with_a_fixed_maximum_length() {
        fn input(body: &str) -> SaveChapterRequest<'_> {
            SaveChapterRequest {
                book_id: 1,
                chapter_id: None,
                number: 1,
                expected_revision: 0,
                title: "Глава",
                body,
                access: "free",
                price_amount: 0,
                command_key: KEY,
            }
        }
        assert_eq!(
            save_chapter(input(&"я".repeat(50_000)))
                .unwrap()
                .body
                .chars()
                .count(),
            50_000
        );
        assert_eq!(
            save_chapter(input(&"я".repeat(50_001))).unwrap_err(),
            AuthorError::Invalid
        );
        assert!(save_chapter(input("")).is_err());
        assert!(save_chapter(SaveChapterRequest {
            expected_revision: 1,
            ..input("hello")
        })
        .is_err());
        assert_eq!(save_chapter(input("a\r\nb")).unwrap().body, "a\nb");
        assert_eq!(
            save_chapter(SaveChapterRequest {
                number: 0,
                ..input("auto")
            })
            .unwrap()
            .number,
            0
        );
        assert!(save_chapter(SaveChapterRequest {
            number: -1,
            ..input("bad")
        })
        .is_err());
        assert!(save_chapter(SaveChapterRequest {
            number: 0,
            chapter_id: Some(1),
            expected_revision: 1,
            ..input("bad edit")
        })
        .is_err());
    }

    #[test]
    fn paid_chapter_requires_a_positive_price() {
        const FREE: &str = ChapterAccess::Free.as_str();
        const PAID: &str = ChapterAccess::Paid.as_str();
        assert_eq!((FREE, PAID), ("free", "paid"));
        let base = SaveChapterRequest {
            book_id: 1,
            chapter_id: Some(1),
            number: 1,
            expected_revision: 1,
            title: "Глава",
            body: "Текст",
            access: PAID,
            price_amount: 0,
            command_key: KEY,
        };
        assert_eq!(save_chapter(base).unwrap_err(), AuthorError::Invalid);
    }
}
