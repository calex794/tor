//! B-12: order keys are presentation data, never canonical chapter numbers.
const CANONICAL_STEP: i64 = 1 << 32;
pub const MAX_MOVE_GROUP: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayOrderError {
    InvalidBounds,
    InvalidSelection,
    DenseInterval,
}

/// Existing rows have this stable order without a backfill or a live write.
pub fn canonical_order_key(chapter_no: i32) -> Result<i64, DisplayOrderError> {
    if chapter_no <= 0 {
        return Err(DisplayOrderError::InvalidBounds);
    }
    Ok(i64::from(chapter_no) * CANONICAL_STEP)
}

/// The next canonical number is reserved for ordinary appends. Include all
/// existing numbers in the high-water mark, even archived/deleted chapters.
pub fn append_order_ceiling(highest_chapter_no: i32) -> Result<i64, DisplayOrderError> {
    if highest_chapter_no < 0 {
        return Err(DisplayOrderError::InvalidBounds);
    }
    match highest_chapter_no.checked_add(1) {
        Some(next) => canonical_order_key(next),
        None => Ok(i64::MAX),
    }
}

/// Assign keys in the given selection order between two stable neighbors.
/// Database callers must first prove Book scope, the reviewed TOC revision,
/// adjacency after removing the selection, and that ranks are still free.
pub fn ranks_between(
    left: Option<i64>,
    right: Option<i64>,
    ceiling: i64,
    count: usize,
) -> Result<Vec<i64>, DisplayOrderError> {
    if !(1..=MAX_MOVE_GROUP).contains(&count) {
        return Err(DisplayOrderError::InvalidSelection);
    }
    let lower = left.unwrap_or(0);
    let upper = right.unwrap_or(ceiling);
    if lower < 0 || lower >= upper || upper > ceiling || right == Some(ceiling) {
        return Err(DisplayOrderError::InvalidBounds);
    }
    let count = i64::try_from(count).map_err(|_| DisplayOrderError::InvalidSelection)?;
    let step = (upper - lower) / (count + 1);
    if step == 0 {
        return Err(DisplayOrderError::DenseInterval);
    }
    Ok((1..=count).map(|offset| lower + step * offset).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reorder_ranks_preserve_gaps_and_append_ceiling() {
        let first = canonical_order_key(1).unwrap();
        let hidden_or_deleted = canonical_order_key(8).unwrap();
        let last = canonical_order_key(12).unwrap();
        let ceiling = append_order_ceiling(12).unwrap();
        let early = ranks_between(None, Some(first), ceiling, 1).unwrap();
        let middle = ranks_between(Some(hidden_or_deleted), Some(last), ceiling, 3).unwrap();
        let tail = ranks_between(Some(last), None, ceiling, 1).unwrap();
        assert!(0 < early[0] && early[0] < first);
        assert!(hidden_or_deleted < middle[0] && middle[2] < last);
        assert!(middle.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(last < tail[0] && tail[0] < canonical_order_key(13).unwrap());
    }

    #[test]
    fn reorder_refuses_invalid_or_dense_ranges_without_renumbering() {
        assert_eq!(
            ranks_between(Some(8), Some(10), 100, 2),
            Err(DisplayOrderError::DenseInterval)
        );
        assert_eq!(
            ranks_between(Some(10), Some(8), 100, 1),
            Err(DisplayOrderError::InvalidBounds)
        );
        assert_eq!(
            ranks_between(None, Some(100), 100, 1),
            Err(DisplayOrderError::InvalidBounds)
        );
        assert_eq!(
            ranks_between(None, None, 1000, MAX_MOVE_GROUP + 1),
            Err(DisplayOrderError::InvalidSelection)
        );
        assert_eq!(
            canonical_order_key(0),
            Err(DisplayOrderError::InvalidBounds)
        );
        assert_eq!(
            append_order_ceiling(-1),
            Err(DisplayOrderError::InvalidBounds)
        );
        let last = canonical_order_key(i32::MAX).unwrap();
        assert!(last < append_order_ceiling(i32::MAX).unwrap());
        assert_eq!(
            ranks_between(Some(last), None, i64::MAX, 1).unwrap().len(),
            1
        );
    }
}
