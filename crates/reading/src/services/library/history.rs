//! Private, first-completion history. No chapter bodies or access grants.

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReadingHistoryItem {
    pub book_id: i64,
    pub book_title: String,
    pub chapter_id: i64,
    pub chapter_no: i32,
    pub chapter_title: String,
    pub completed_msk: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReadingHistoryPage {
    pub items: Vec<ReadingHistoryItem>,
    pub next_before: Option<i64>,
}
