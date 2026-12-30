//! Owner-only table of contents metadata, never chapter bodies or storage URLs.
use super::authoring::{OwnedChapterCursor, OwnedChapterSummary};

pub struct OwnerTocChapter {
    pub chapter: OwnedChapterSummary,
    pub reader_visible: bool,
    pub republishing: bool,
    /// UTC, only for the current scheduled edition or a future legacy release.
    pub scheduled_utc: Option<String>,
    pub schedule_claimed: bool,
}

pub struct OwnerTocPage {
    pub chapters: Vec<OwnerTocChapter>,
    pub next: Option<OwnedChapterCursor>,
    pub display_order_revision: i64,
}
