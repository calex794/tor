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

/// Read-only import projection. All occupied numbers are represented, but a
/// deleted, held or archived chapter exposes no title or content.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportTocState {
    Published,
    AwaitingApproval,
    Delayed,
    /// Existing edition whose normal publication readiness cannot be proved.
    /// This is a defensive condition, not a user-facing draft mode.
    Unavailable,
    Reserved,
}

#[derive(Debug, serde::Serialize)]
pub struct ImportTocEntry {
    pub number: i32,
    pub title: Option<String>,
    pub state: ImportTocState,
    /// String preserves full BIGINT precision in browser JavaScript.
    pub order_key: String,
}

#[derive(Debug, serde::Serialize)]
pub struct ImportTocPage {
    pub entries: Vec<ImportTocEntry>,
    pub next: Option<String>,
    pub display_order_revision: String,
    pub highest_number: i32,
    pub public_book: bool,
    pub reader_visible_book: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImportTocCursor {
    pub(crate) book: i64,
    pub(crate) revision: i64,
    pub(crate) highest: i32,
    pub(crate) public_book: bool,
    pub(crate) reader_visible_book: bool,
    pub(crate) after: i64,
}

impl ImportTocCursor {
    pub fn parse(raw: &str) -> Option<Self> {
        if raw.len() > 96 {
            return None;
        }
        let parts: Vec<_> = raw.split(':').collect();
        let [book, revision, highest, public, visible, after] = parts.as_slice() else {
            return None;
        };
        let flag = |value: &str| match value {
            "0" => Some(false),
            "1" => Some(true),
            _ => None,
        };
        let cursor = Self {
            book: book.parse().ok()?,
            revision: revision.parse().ok()?,
            highest: highest.parse().ok()?,
            public_book: flag(public)?,
            reader_visible_book: flag(visible)?,
            after: after.parse().ok()?,
        };
        (cursor.book > 0
            && cursor.revision >= 0
            && cursor.highest > 0
            && cursor.after > 0
            && (!cursor.reader_visible_book || cursor.public_book))
            .then_some(cursor)
    }

    pub(crate) fn encode(self) -> String {
        format!(
            "{}:{}:{}:{}:{}:{}",
            self.book,
            self.revision,
            self.highest,
            u8::from(self.public_book),
            u8::from(self.reader_visible_book),
            self.after
        )
    }
}

#[cfg(test)]
mod import_toc_cursor_tests {
    use super::ImportTocCursor;

    #[test]
    fn cursor_is_book_bound_and_keeps_bigint_precision() {
        let raw = "42:7:1500:1:1:9007199254740993";
        let cursor = ImportTocCursor::parse(raw).unwrap();
        assert_eq!(cursor.book, 42);
        assert_eq!(cursor.after, 9_007_199_254_740_993);
        assert_eq!(cursor.encode(), raw);
    }

    #[test]
    fn rejects_bad_and_inconsistent_cursors() {
        for raw in [
            "",
            "0:0:1:1:1:2",
            "1:-1:1:1:1:2",
            "1:0:0:1:1:2",
            "1:0:1:0:1:2",
            "1:0:1:2:0:2",
            "1:0:1:1:1:-2",
            "1:0:1:1:1:2:3",
            "1:0:1:1:1:9223372036854775808",
        ] {
            assert!(ImportTocCursor::parse(raw).is_none(), "{raw}");
        }
    }
}
