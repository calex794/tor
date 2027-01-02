//! Owner-scoped book list read model. No database or HTTP dependencies.
#[derive(Debug)]
pub struct OwnedBookListRow {
    pub id: i64,
    pub title: String,
    pub state: String,
    pub chapter_count: i64,
    pub paid_count: i64,
    pub last_release_date: Option<String>,
}

#[derive(Debug, Default)]
pub struct OwnedBooksPage {
    pub books: Vec<OwnedBookListRow>,
    pub search: String,
    pub filter: String,
    pub before: Option<i64>,
    pub next: Option<i64>,
}

// Pilot bound for a frozen owner-list order, not a limit on owned books.
// Larger results must use a narrower filter or the existing cursor path.
pub const MAX_OWNER_SNAPSHOT_IDS: usize = 16_384;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnedBookSort {
    Registered,
    Title,
    Chapters,
    Release,
}

impl OwnedBookSort {
    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw {
            "registered" => Self::Registered,
            "title" => Self::Title,
            "chapters" => Self::Chapters,
            "release" => Self::Release,
            _ => return None,
        })
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Registered => "registered",
            Self::Title => "title",
            Self::Chapters => "chapters",
            Self::Release => "release",
        }
    }
}

/// Normalized query identity. Page number is deliberately not part of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedBookListSpec {
    pub search: String,
    pub filter: String,
    pub sort: OwnedBookSort,
    pub descending: bool,
    pub page_size: u16,
}

impl OwnedBookListSpec {
    pub fn new(
        search: Option<&str>,
        filter: Option<&str>,
        sort: Option<&str>,
        direction: Option<&str>,
        page_size: Option<u16>,
    ) -> Option<Self> {
        let search = search.unwrap_or("").trim();
        let filter = filter.unwrap_or("all");
        let page_size = page_size.unwrap_or(25);
        if search.chars().count() > 160
            || search.contains('\0')
            || !matches!(filter, "all" | "moderation" | "unpublished")
            || !matches!(page_size, 25 | 50 | 100)
        {
            return None;
        }
        let descending = match direction.unwrap_or("desc") {
            "desc" => true,
            "asc" => false,
            _ => return None,
        };
        Some(Self {
            search: search.to_owned(),
            filter: filter.to_owned(),
            sort: OwnedBookSort::parse(sort.unwrap_or("registered"))?,
            descending,
            page_size,
        })
    }
}
