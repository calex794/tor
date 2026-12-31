//! Owner-only table of contents metadata, never chapter bodies or storage URLs.
use super::authoring::{OwnedChapterCursor, OwnedChapterSummary};

pub struct OwnerTocChapter {
    pub chapter: OwnedChapterSummary,
    pub reader_visible: bool,
    pub republishing: bool,
    /// UTC, only for the current scheduled edition or a future legacy release.
    pub scheduled_utc: Option<String>,
    pub schedule_claimed: bool,
    /// Prepared edition in the book's shared queue, independently of its timer.
    pub in_delayed_queue: bool,
    /// Read-only estimate in Moscow time; absent on pause or a blocked queue.
    pub queue_date_moscow: Option<String>,
}

pub struct OwnerTocPage {
    pub chapters: Vec<OwnerTocChapter>,
    pub next: Option<OwnedChapterCursor>,
    pub display_order_revision: i64,
}
