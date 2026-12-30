//! Independent reading-position and decimal command checks.
use crate::finance_model::{byte, signed, word};
use tor_reading::services::{
    progress::{ReadingPlace, valid_place, valid_text_place, is_completed_place},
    sync::{checked_place, positive_id},
};

fn decimal(raw: &str) -> Option<i64> {
    if raw.is_empty() || raw.len() > 19 { return None; }
    let mut total = 0_i128;
    for b in raw.bytes() {
        if !(b'0'..=b'9').contains(&b) { return None; }
        total = total * 10 + i128::from(b - b'0');
    }
    i64::try_from(total).ok().filter(|n| *n > 0)
}

fn check_place(blocks: &[String], block: i32, offset: i32, revision: i64) {
    let place = ReadingPlace { block_index: block, char_offset: offset };
    let selected = if block > 0 { blocks.get((block - 1) as usize) } else { None };
    let length = selected.map(|s| s.chars().map(char::len_utf16).sum::<usize>());
    let inside = offset >= 0 && offset <= 100_000 && length.is_some_and(|n| offset as usize <= n);
    assert_eq!(valid_text_place(place, blocks).is_ok(), inside);
    assert_eq!(valid_place(block, blocks.len()).is_ok(), selected.is_some());
    let last = blocks.iter().enumerate().filter(|(_, s)| s.chars().any(|c| !c.is_whitespace())).last();
    let complete = last.is_some_and(|(index, text)| {
        i64::from(block) == index as i64 + 1
            && i64::from(offset) == text.chars().map(|c| c.len_utf16() as i64).sum::<i64>()
    });
    assert_eq!(is_completed_place(place, blocks), complete);
    assert_eq!(checked_place(place, revision).is_ok(),
               block >= 1 && block <= 200 && offset >= 0 && offset <= 100_000 && revision >= 0);
}

pub fn check_reading_progress(data: &[u8]) {
    let raw = String::from_utf8_lossy(data);
    assert_eq!(positive_id(&raw).ok(), decimal(&raw));
    let number = signed(data, 0);
    for id in [number.to_string(), format!("0{}", number), format!("+{}", number)] {
        assert_eq!(positive_id(&id).ok(), decimal(&id));
    }
    let blocks: Vec<_> = raw.split('\0').take(8).map(str::to_owned).collect();
    let revision = signed(data, 8);
    check_place(&blocks, i32::from_le_bytes(word(data, 16)), i32::from_le_bytes(word(data, 20)), revision);
    for (index, text) in blocks.iter().enumerate() {
        let end = text.chars().map(char::len_utf16).sum::<usize>() as i32;
        for offset in [-1, 0, end.saturating_sub(1), end, end + 1] {
            check_place(&blocks, index as i32 + 1, offset, revision);
        }
    }
    let fixed = vec!["A😀".to_owned(), "书".to_owned(), " ".to_owned()];
    check_place(&fixed, 2, i32::from(byte(data, 0) % 3), 0);
    let revision = if byte(data, 1) % 2 == 0 { i64::MAX } else { -1 };
    check_place(&fixed, 200, 100_000, revision);
    check_place(&fixed, 201, 100_001, revision);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_progress_controls() {
        for raw in ["", "0", "0001", "1", "9223372036854775807", "9223372036854775808", "+1", "１"] {
            assert_eq!(positive_id(raw).ok(), decimal(raw));
        }
        let blocks = vec!["😀".repeat(50_000), " ".into()];
        for offset in [99_999, 100_000, 100_001] {
            check_place(&blocks, 1, offset, 0);
        }
    }
}
