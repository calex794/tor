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
