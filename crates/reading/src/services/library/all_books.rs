//! Deduplicated direct-book library projection, independent of entitlements.

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AllLibraryBook {
    pub book_id: i64,
    pub title: String,
    pub saved: bool,
    pub positioned: bool,
    pub completed: bool,
    pub purchased: bool,
    pub pending_deletion: bool,
    pub ordinary_deleted: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AllLibraryBookPage {
    pub items: Vec<AllLibraryBook>,
    pub next_before: Option<i64>,
}
