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
    highest_chapter_no
        .checked_add(1)
        .map_or(Ok(i64::MAX), canonical_order_key)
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

/// Calculate a group's next ranks in its existing display order. Old ranks
/// are treated as occupied unless the entire group is already at the target.
/// This permits row-wise SQL updates under an immediate unique index without
/// transient collisions, temporary keys, or edits to unselected chapters.
pub fn group_destination_keys(
    left: Option<i64>,
    right: Option<i64>,
    ceiling: i64,
    current_keys: &[i64],
) -> Result<Vec<i64>, DisplayOrderError> {
    if !(1..=MAX_MOVE_GROUP).contains(&current_keys.len())
        || current_keys.iter().any(|&key| key <= 0 || key >= ceiling)
        || current_keys.windows(2).any(|pair| pair[0] >= pair[1])
    {
        return Err(DisplayOrderError::InvalidSelection);
    }
    let lower = left.unwrap_or(0);
    let upper = right.unwrap_or(ceiling);
    if lower < 0
        || lower >= upper
        || upper > ceiling
        || right == Some(ceiling)
        || left.is_some_and(|key| current_keys.contains(&key))
        || right.is_some_and(|key| current_keys.contains(&key))
    {
        return Err(DisplayOrderError::InvalidBounds);
    }
    if current_keys.iter().all(|&key| lower < key && key < upper) {
        return Ok(current_keys.to_vec());
    }
    let occupied: Vec<i64> = current_keys
        .iter()
        .copied()
        .filter(|&key| lower < key && key < upper)
        .collect();
    let occupied_count =
        i64::try_from(occupied.len()).map_err(|_| DisplayOrderError::InvalidSelection)?;
    let count =
        i64::try_from(current_keys.len()).map_err(|_| DisplayOrderError::InvalidSelection)?;
    let step = (upper - lower - occupied_count) / (count + 1);
    if step == 0 {
        return Err(DisplayOrderError::DenseInterval);
    }

    // Map an ordinal in the free slots back onto the real sparse integer axis.
    let mut skipped = 0;
    let mut ranks = Vec::with_capacity(current_keys.len());
    for ordinal in 1..=count {
        let skipped_count =
            i64::try_from(skipped).map_err(|_| DisplayOrderError::InvalidSelection)?;
        let mut candidate = lower + ordinal * step + skipped_count;
        while skipped < occupied.len() && occupied[skipped] <= candidate {
            candidate += 1;
            skipped += 1;
        }
        ranks.push(candidate);
    }
    Ok(ranks)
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
        assert_eq!(append_order_ceiling(0), canonical_order_key(1));
        assert_eq!(append_order_ceiling(i32::MAX - 1), Ok(last));
        assert_eq!(append_order_ceiling(i32::MAX), Ok(i64::MAX));
        assert!(last < append_order_ceiling(i32::MAX).unwrap());
        assert_eq!(
            ranks_between(Some(last), None, i64::MAX, 1).unwrap().len(),
            1
        );
    }

    #[test]
    fn group_move_never_reuses_an_old_rank_or_moves_an_already_adjacent_group() {
        let original = [10, 20, 45, 59, 83];
        let ranks = group_destination_keys(Some(30), Some(65), 100, &original).unwrap();
        assert_eq!(ranks.len(), original.len());
        assert!(ranks.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(ranks
            .iter()
            .all(|key| (31..65).contains(key) && !original.contains(key)));
        assert_eq!(
            group_destination_keys(Some(9), Some(84), 100, &original),
            Ok(original.to_vec())
        );
    }

    #[test]
    fn group_move_preserves_bounds_near_maximum_order_key() {
        let lower = i64::MAX - 1_000;
        let original = [1, 2, i64::MAX - 2];
        let ranks = group_destination_keys(Some(lower), None, i64::MAX, &original).unwrap();
        assert_eq!(ranks.len(), original.len());
        assert!(ranks.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(ranks
            .iter()
            .all(|key| lower < *key && *key < i64::MAX && !original.contains(key)));
    }

    #[test]
    fn group_move_refuses_an_occupied_neighbor_and_dense_space() {
        assert_eq!(
            group_destination_keys(Some(3), Some(7), 100, &[1, 4, 5]),
            Err(DisplayOrderError::DenseInterval)
        );
        assert_eq!(
            group_destination_keys(Some(4), Some(7), 100, &[1, 4, 5]),
            Err(DisplayOrderError::InvalidBounds)
        );
        assert_eq!(
            group_destination_keys(Some(4), Some(7), 100, &[2, 1, 5]),
            Err(DisplayOrderError::InvalidSelection)
        );
    }
}
