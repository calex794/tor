//! Independent, bounded reference arithmetic for synthetic finance fixtures.
use tor_commerce::domain::money::MoneyMinor;
use tor_contracts::paid_delivery::PositiveId;

pub(crate) fn word<const N: usize>(data: &[u8], start: usize) -> [u8; N] {
    let mut out = [0; N];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = data.get(start + index).copied().unwrap_or_default();
    }
    out
}

pub(crate) fn byte(data: &[u8], index: usize) -> u8 {
    data.get(index).copied().unwrap_or_default()
}

pub(crate) fn signed(data: &[u8], index: usize) -> i64 {
    i64::from_le_bytes(word(data, index))
}

pub(crate) fn nonnegative(value: i64) -> i64 {
    value & i64::MAX
}

pub(crate) fn id(value: i64) -> PositiveId {
    PositiveId::new(value).expect("positive synthetic identity")
}

pub(crate) fn minor(value: i64) -> MoneyMinor {
    MoneyMinor::new(value).expect("nonnegative synthetic amount")
}

// Reference largest-remainder calculation uses pairwise rank, rather than
// the production sorting implementation. Caller supplies positive weights,
// distinct IDs and an exact denominator. O(n^2) on small bounded fixtures.
pub(crate) fn reference_apportion(
    total: i64, weights: &[(i64, i64)], denominator: i128,
) -> Vec<(i64, i64)> {
    assert!(total >= 0 && denominator > 0);
    assert_eq!(weights.iter().map(|&(_, w)| i128::from(w)).sum::<i128>(), denominator);
    let fractions: Vec<_> = weights.iter().map(|&(recipient, weight)| {
        assert!(weight > 0);
        let product = i128::from(total) * i128::from(weight);
        (recipient, product / denominator, product % denominator)
    }).collect();
    let remaining = i128::from(total) - fractions.iter().map(|x| x.1).sum::<i128>();
    assert!((0..=fractions.len() as i128).contains(&remaining));
    let mut result: Vec<_> = fractions.iter().map(|&(recipient, floor, fraction)| {
        let rank = fractions.iter().filter(|&&(other, _, rest)| {
            rest > fraction || (rest == fraction && other < recipient)
        }).count() as i128;
        (recipient, i64::try_from(floor + i128::from(rank < remaining)).unwrap())
    }).collect();
    result.sort_unstable_by_key(|x| x.0);
    result
}

pub(crate) fn partition(total: u16, count: usize, data: &[u8], offset: usize) -> Vec<u16> {
    assert!(count > 0 && count <= usize::from(total));
    let mut remaining = total;
    (0..count).map(|index| {
        let value = if index + 1 == count {
            remaining
        } else {
            let max = remaining - u16::try_from(count - index - 1).unwrap();
            1 + u16::from_le_bytes(word(data, offset + 2 * index)) % max
        };
        remaining -= value;
        value
    }).collect()
}
