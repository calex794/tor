//! Validated, bounded keyset cursor for public chapter lists (C-03 / S005).
#![forbid(unsafe_code)]

pub const DEFAULT_PAGE_SIZE: u16 = 100;
pub const MAX_PAGE_SIZE: u16 = 100;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TocCursor {
    pub chapter_no: i32,
    pub chapter_id: i64,
}

impl TocCursor {
    /// The cursor is a public position, never a permission or a database query.
    pub fn parse(input: &str) -> Option<Self> {
        if input.len() > 40 {
            return None;
        }
        let (number, id) = input.split_once('.')?;
        if number.is_empty()
            || id.is_empty()
            || !number.bytes().all(|byte| byte.is_ascii_digit())
            || !id.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        let chapter_no = number.parse::<i32>().ok()?;
        let chapter_id = id.parse::<i64>().ok()?;
        if chapter_no <= 0 || chapter_id <= 0 {
            return None;
        }
        Some(Self {
            chapter_no,
            chapter_id,
        })
    }

    pub fn encode(chapter_no: i32, chapter_id: u64) -> String {
        format!("{chapter_no}.{chapter_id}")
    }

    /// Keep old tokens on unchanged Books. Moved Books bind paging to the revision.
    pub fn parse_at_revision(input: &str) -> Option<(Self, i64)> {
        if input.len() > 60 {
            return None;
        }
        let Some((revision, position)) = input.split_once(':') else {
            return Self::parse(input).map(|cursor| (cursor, 0));
        };
        if revision.is_empty() || !revision.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let revision = revision.parse::<i64>().ok()?;
        if revision <= 0 {
            return None;
        }
        Self::parse(position).map(|cursor| (cursor, revision))
    }

    pub fn encode_at_revision(chapter_no: i32, chapter_id: u64, revision: i64) -> String {
        let position = Self::encode(chapter_no, chapter_id);
        if revision == 0 {
            position
        } else {
            format!("{revision}:{position}")
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TocWindowPosition {
    Around(u64),
    Before(TocCursor),
    After(TocCursor),
}

/// Public chapter metadata only; cursors are positions, not access grants.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TocWindowPage {
    pub chapters: Vec<super::PublicChapterLink>,
    pub before_cursor: Option<String>,
    pub after_cursor: Option<String>,
    pub total_chapters: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_revision_retains_legacy_identity_and_rejects_malformed_tokens() {
        let expected = TocCursor {
            chapter_no: 501,
            chapter_id: 123_456,
        };
        assert_eq!(
            TocCursor::parse_at_revision("501.123456"),
            Some((expected, 0))
        );
        assert_eq!(
            TocCursor::parse_at_revision(&TocCursor::encode_at_revision(501, 123_456, 2)),
            Some((expected, 2))
        );
        for malformed in [
            "0:1.2",
            "-1:1.2",
            "1:2:3.4",
            "1:2.0",
            "99999999999999999999:1.2",
        ] {
            assert!(TocCursor::parse_at_revision(malformed).is_none());
        }
    }

    #[test]
    fn cursor_round_trip_and_rejection() {
        assert_eq!(
            TocCursor::parse(&TocCursor::encode(501, 123_456)),
            Some(TocCursor {
                chapter_no: 501,
                chapter_id: 123_456
            })
        );
        for invalid in [
            "",
            "0.1",
            "1.0",
            "-1.2",
            "1.-2",
            "1.2.3",
            "1",
            "+1.2",
            "1.999999999999999999999",
            "2147483648.1",
            "01.2 ",
            "1.2%20",
        ] {
            assert!(TocCursor::parse(invalid).is_none(), "{invalid}");
        }
    }
}
