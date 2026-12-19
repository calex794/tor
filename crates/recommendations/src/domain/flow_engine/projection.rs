//! Pure bounded per-occurrence projection. Exact request replays never enter this function.
use crate::domain::exposure::{Counts, ExposureError};

pub type Masks = [u128; 3];

pub struct Projection {
    pub masks: Masks,
    pub deltas: Vec<Counts>,
}

pub fn project(
    count: usize,
    mut masks: Masks,
    register: bool,
    receipts: &[Masks],
) -> Result<Projection, ExposureError> {
    if !(1..=128).contains(&count) || receipts.len() > 8 {
        return Err(ExposureError::Invalid);
    }
    let limit = u128::MAX >> (128 - count);
    if masks.iter().any(|m| *m & !limit != 0)
        || (masks[1] | masks[2]) & !masks[0] != 0
        || receipts.iter().flatten().any(|m| *m & !limit != 0)
        || register && masks != [0; 3]
    {
        return Err(ExposureError::Invalid);
    }
    let mut deltas = vec![
        Counts {
            opportunities: i64::from(register),
            ..Counts::default()
        };
        count
    ];
    // Persisted admission ordinal determines the duplicate-bit interpretation.
    for incoming in receipts {
        let next = [
            masks[0] | incoming[0] | incoming[1] | incoming[2],
            masks[1] | incoming[1],
            masks[2] | incoming[2],
        ];
        for (i, delta) in deltas.iter_mut().enumerate() {
            let bit = 1_u128 << i;
            delta.rendered += i64::from((next[0] & !masks[0]) & bit != 0);
            delta.views += i64::from((next[1] & !masks[1]) & bit != 0);
            delta.clicks += i64::from((next[2] & !masks[2]) & bit != 0);
            delta.replayed += (0..3)
                .map(|kind| i64::from(incoming[kind] & masks[kind] & bit != 0))
                .sum::<i64>();
        }
        masks = next;
    }
    Ok(Projection { masks, deltas })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_keeps_occurrences_and_implicit_rendering() {
        let high = 1_u128 << 64;
        let receipts = [[1, 0, 1 << 7], [1 | high, high, 1 << 7]];
        let both = project(65, [0; 3], true, &receipts).unwrap();
        assert_eq!(both.masks, [1 | (1 << 7) | high, high, 1 << 7]);
        assert_eq!(both.deltas[0].replayed, 1);
        assert_eq!(both.deltas[7].replayed, 1);
        assert_eq!(both.deltas[7].rendered, 1);
        assert_eq!(both.deltas[64].views, 1);
        assert_eq!(both.deltas[64].clicks, 0);
        let first = project(65, [0; 3], true, &receipts[..1]).unwrap();
        let second = project(65, first.masks, false, &receipts[1..]).unwrap();
        assert_eq!(second.masks, both.masks);
        for (i, row) in both.deltas.iter().enumerate() {
            let a = first.deltas[i];
            let b = second.deltas[i];
            assert_eq!(row.opportunities, a.opportunities + b.opportunities);
            assert_eq!(row.rendered, a.rendered + b.rendered);
            assert_eq!(row.views, a.views + b.views);
            assert_eq!(row.clicks, a.clicks + b.clicks);
            assert_eq!(row.replayed, a.replayed + b.replayed);
        }
        assert!(project(64, [0; 3], true, &receipts).is_err());
    }
}
