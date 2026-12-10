//! A reading place is a private cursor, never a purchase or an access grant.
#![forbid(unsafe_code)]

/// Use the exact versioned B/I parser contract, not a duplicate grammar.
pub use tor_contracts::reader_manifest::reader_blocks;

/// Reading position in UTF-16 code units, matching the browser DOM Text.offset.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReadingPlace {
    pub block_index: i32,
    pub char_offset: i32,
}

/// State of a saved anchor for the version currently published to a reader.
/// Older positions are not silently mapped onto changed chapter text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SavedPlaceState {
    NotSaved,
    Current(ReadingPlace),
    PreviousVersion,
}

pub fn valid_text_place(place: ReadingPlace, blocks: &[String]) -> Result<(), ProgressError> {
    let text = usize::try_from(place.block_index)
        .ok()
        .and_then(|index| index.checked_sub(1))
        .and_then(|index| blocks.get(index))
        .ok_or(ProgressError::Invalid)?;
    if place.char_offset < 0
        || place.char_offset > 100_000
        || usize::try_from(place.char_offset)
            .ok()
            .is_none_or(|v| v > text.encode_utf16().count())
    {
        return Err(ProgressError::Invalid);
    }
    Ok(())
}

/// Only the exact end of the last non-blank, server-parsed readable block
/// is an eligible completion position. This is not proof of human attention.
pub fn is_completed_place(place: ReadingPlace, blocks: &[String]) -> bool {
    blocks
        .iter()
        .enumerate()
        .rev()
        .find(|(_, block)| !block.trim().is_empty())
        .is_some_and(|(index, block)| {
            usize::try_from(place.block_index)
                .is_ok_and(|position| position.checked_sub(1) == Some(index))
                && usize::try_from(place.char_offset).ok() == Some(block.encode_utf16().count())
        })
}

#[derive(Clone, Debug)]
pub struct ContinueReading {
    pub book_id: i64,
    pub book_title: String,
    pub chapter_id: i64,
    pub chapter_no: i32,
    pub chapter_title: String,
    /// Zero when the saved version is no longer current; never invent a
    /// position in edited text.
    pub block_index: i32,
    /// True only when a finalized ordinary deletion has an exact actor-owned free pin.
    pub archived_saved: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProgressError {
    Unavailable,
    NotFound,
    StaleVersion,
    Invalid,
}

pub fn valid_place(block_index: i32, block_count: usize) -> Result<(), ProgressError> {
    if block_index <= 0 || !usize::try_from(block_index).is_ok_and(|n| n <= block_count) {
        return Err(ProgressError::Invalid);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_cover_entire_text_without_loss() {
        let source = (0..1200)
            .map(|i| format!("Текст {i}"))
            .collect::<Vec<_>>()
            .join("\n\n");
        let blocks = reader_blocks(&source);
        assert_eq!(blocks.len(), 200);
        assert_eq!(blocks.join("\n\n"), source);
    }

    #[test]
    fn imported_windows_line_endings_match_browser_text() {
        assert_eq!(reader_blocks("A\r\n\r\nB\rC"), vec!["A", "B\nC"]);
    }

    #[test]
    fn position_uses_utf16_units_and_rejects_outside_text() {
        let text = reader_blocks("т😀a\n\nSecond");
        assert_eq!(text[0].encode_utf16().count(), 4);
        assert!(valid_text_place(
            ReadingPlace {
                block_index: 1,
                char_offset: 4
            },
            &text
        )
        .is_ok());
        assert_eq!(
            valid_text_place(
                ReadingPlace {
                    block_index: 1,
                    char_offset: 5
                },
                &text
            ),
            Err(ProgressError::Invalid)
        );
        assert_eq!(
            valid_text_place(
                ReadingPlace {
                    block_index: 0,
                    char_offset: 0
                },
                &text
            ),
            Err(ProgressError::Invalid)
        );
        assert_eq!(
            valid_text_place(
                ReadingPlace {
                    block_index: 1,
                    char_offset: -1
                },
                &text
            ),
            Err(ProgressError::Invalid)
        );
    }

    #[test]
    fn completion_requires_exact_last_readable_utf16_offset() {
        let blocks = reader_blocks("Начало\n\nКонец😀\n\n");
        assert_eq!(blocks.len(), 3);
        assert!(!is_completed_place(
            ReadingPlace {
                block_index: 1,
                char_offset: 6
            },
            &blocks
        ));
        assert!(!is_completed_place(
            ReadingPlace {
                block_index: 2,
                char_offset: 6
            },
            &blocks
        ));
        assert!(is_completed_place(
            ReadingPlace {
                block_index: 2,
                char_offset: 7
            },
            &blocks
        ));
        assert!(!is_completed_place(
            ReadingPlace {
                block_index: 3,
                char_offset: 0
            },
            &blocks
        ));
        assert!(!is_completed_place(
            ReadingPlace {
                block_index: 1,
                char_offset: 0
            },
            &reader_blocks("  ")
        ));
    }

    #[test]
    fn extreme_signed_coordinates_never_identify_a_readable_block() {
        let blocks = reader_blocks("A😀");
        for block_index in [i32::MIN, -1, 0, 2, i32::MAX] {
            let place = ReadingPlace {
                block_index,
                char_offset: 3,
            };
            assert_eq!(
                valid_text_place(place, &blocks),
                Err(ProgressError::Invalid)
            );
            assert!(!is_completed_place(place, &blocks));
        }
        for char_offset in [i32::MIN, -1, 2, 4, i32::MAX] {
            let place = ReadingPlace {
                block_index: 1,
                char_offset,
            };
            assert!(!is_completed_place(place, &blocks));
        }
    }

    #[test]
    fn valid_place_preserves_positive_inclusive_bounds() {
        assert_eq!(valid_place(1, 0), Err(ProgressError::Invalid));
        assert_eq!(
            valid_place(i32::MIN, usize::MAX),
            Err(ProgressError::Invalid)
        );
        assert_eq!(valid_place(-1, usize::MAX), Err(ProgressError::Invalid));
        assert_eq!(valid_place(0, usize::MAX), Err(ProgressError::Invalid));
        assert_eq!(valid_place(1, 1), Ok(()));
        assert_eq!(valid_place(2, 2), Ok(()));
        assert_eq!(valid_place(3, 2), Err(ProgressError::Invalid));
        assert_eq!(valid_place(i32::MAX, usize::MAX), Ok(()));
    }

    #[test]
    fn blocks_keep_original_html_as_data() {
        assert_eq!(
            reader_blocks("a\n\n<script>x</script>"),
            vec!["a", "<script>x</script>"]
        );
        assert_eq!(reader_blocks("single").len(), 1);
        assert!(valid_place(1, 1).is_ok());
        assert_eq!(valid_place(0, 1), Err(ProgressError::Invalid));
        assert_eq!(valid_place(201, 200), Err(ProgressError::Invalid));
    }
}
