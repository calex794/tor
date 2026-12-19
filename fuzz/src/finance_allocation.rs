//! Exact synthetic creator and Layer allocations; no posting or external payments.
use std::collections::BTreeSet;
use tor_commerce::domain::{
    layer_allocation::{AttributionInputs, BookWeighting, FrozenBook, FrozenParticipant, preview_layer_attribution},
    revenue_allocation::{RevenueAllocationError, RevenueAllocationPolicy, RevenueShare, calculate_purchase_allocation},
};
use crate::finance_model::{byte, id, minor, nonnegative, partition, reference_apportion, signed, word};

fn check_revenue(gross: i64, fee: u16, shares: &[RevenueShare], deadline: Option<i64>) {
    let policy = RevenueAllocationPolicy::new("synthetic-v1", fee);
    assert_eq!(policy.is_ok(), fee <= 10_000);
    let Ok(policy) = policy else { return; };
    let mut identities = BTreeSet::new();
    let valid = gross > 0 && !shares.is_empty()
        && shares.iter().all(|x| (1..=100).contains(&x.share_percent) && identities.insert(x.recipient_id.get()))
        && shares.iter().map(|x| u32::from(x.share_percent)).sum::<u32>() == 100;
    let result = calculate_purchase_allocation(minor(gross), &policy, shares);
    assert_eq!(result.is_ok(), valid);
    if let Ok(allocation) = result {
        let product = i128::from(gross) * i128::from(fee);
        let fee_expected = product / 10_000 + i128::from(product % 10_000 >= 5_000);
        let pool = i64::try_from(i128::from(gross) - fee_expected).unwrap();
        assert_eq!(allocation.policy_version, "synthetic-v1");
        assert_eq!(allocation.gross_minor.get(), gross);
        assert_eq!(i128::from(allocation.platform_fee_minor.get()), fee_expected);
        assert_eq!(allocation.creator_pool_minor.get(), pool);
        let weights: Vec<_> = shares.iter().map(|x| (x.recipient_id.get(), i64::from(x.share_percent))).collect();
        let expected = reference_apportion(pool, &weights, 100);
        assert_eq!(allocation.creators.len(), expected.len());
        assert_eq!(allocation.creators.iter().map(|x| i128::from(x.amount_minor.get())).sum::<i128>(), i128::from(pool));
        for (line, &(recipient, amount)) in allocation.creators.iter().zip(&expected) {
            assert_eq!(line.recipient_id.get(), recipient);
            assert_eq!(line.amount_minor.get(), amount);
            let weight = weights.iter().find(|x| x.0 == recipient).unwrap().1;
            assert_eq!(i64::from(line.share_percent), weight);
        }
        let reversed: Vec<_> = shares.iter().rev().copied().collect();
        assert_eq!(calculate_purchase_allocation(minor(gross), &policy, &reversed).unwrap(), allocation);
        let purchase = id(71);
        let holds = allocation.creator_holds(purchase, deadline);
        if pool == 0 {
            assert!(holds.unwrap().is_empty());
        } else if deadline.is_none() {
            assert_eq!(holds, Err(RevenueAllocationError::MissingRefundDeadline));
        } else if deadline.unwrap() <= 0 {
            assert_eq!(holds, Err(RevenueAllocationError::InvalidRefundDeadline));
        } else {
            let holds = holds.unwrap();
            let positive: Vec<_> = expected.iter().filter(|x| x.1 > 0).collect();
            assert_eq!(holds.len(), positive.len());
            for (hold, line) in holds.iter().zip(positive) {
                assert_eq!(hold.purchase_id, purchase);
                assert_eq!(hold.recipient_id.get(), line.0);
                assert_eq!(hold.amount_minor.get(), line.1);
                assert_eq!(hold.available_at_unix, deadline.unwrap());
            }
        }
    }
}

fn check_layer(input: &AttributionInputs) {
    let preview = preview_layer_attribution(input).expect("valid synthetic policy and snapshot");
    let fee = input.platform_fee_minor.unwrap();
    let pool = input.gross_minor - fee;
    assert_eq!(preview.payment_id, input.payment_id);
    assert_eq!(preview.term_id, input.term_id);
    assert_eq!(preview.currency, "RUB");
    assert_eq!(preview.policy_id, input.policy_id.as_deref().unwrap());
    assert_eq!(preview.gross_minor, input.gross_minor);
    assert_eq!(preview.platform_fee_minor, fee);
    assert_eq!(preview.attributed_minor(), i128::from(input.gross_minor));
    let mut books = input.books.clone();
    books.sort_unstable_by_key(|x| x.book_id);
    let count = books.len() as i64;
    let amounts: Vec<_> = match input.weighting.unwrap() {
        BookWeighting::LegacyEqualLast => books.iter().enumerate().map(|(i, b)| {
            (b.book_id, pool / count + if i + 1 == books.len() { pool % count } else { 0 })
        }).collect(),
        BookWeighting::WeightedLargestRemainder => {
            let weights: Vec<_> = books.iter().map(|b| (b.book_id, i64::from(b.weight_bps.unwrap()))).collect();
            reference_apportion(pool, &weights, 10_000)
        }
    };
    assert_eq!(preview.books.len(), books.len());
    let mirror = preview.full_reversal_draft();
    assert_eq!(mirror.len(), 1 + books.iter().map(|b| b.participants.len()).sum::<usize>());
    assert_eq!(mirror[0].book_id, None);
    assert_eq!(mirror[0].recipient_id, None);
    assert_eq!(mirror[0].share_revision, None);
    assert_eq!(mirror[0].delta_minor, -fee);
    let mut index = 1;
    for ((line, book), &(book_id, amount)) in preview.books.iter().zip(&books).zip(&amounts) {
        assert_eq!(line.book_id, book_id);
        assert_eq!(line.share_revision, book.share_revision);
        assert_eq!(line.amount_minor, amount);
        let weights: Vec<_> = book.participants.iter().map(|p| (p.user_id, i64::from(p.percent))).collect();
        let expected = reference_apportion(amount, &weights, 100);
        assert_eq!(line.participants.len(), expected.len());
        for (member, &(user, paid)) in line.participants.iter().zip(&expected) {
            assert_eq!(member.user_id, user);
            assert_eq!(member.amount_minor, paid);
            assert_eq!(mirror[index].book_id, Some(book_id));
            assert_eq!(mirror[index].recipient_id, Some(user));
            assert_eq!(mirror[index].share_revision, Some(book.share_revision));
            assert_eq!(mirror[index].delta_minor, -paid);
            index += 1;
        }
    }
    assert_eq!(mirror.iter().map(|x| i128::from(x.delta_minor)).sum::<i128>(), -i128::from(input.gross_minor));
    let mut permuted = input.clone();
    permuted.books.reverse();
    for book in &mut permuted.books { book.participants.reverse(); }
    assert_eq!(preview_layer_attribution(&permuted).unwrap(), preview);
}

fn layer_fixture(data: &[u8], gross: i64) {
    let count = 2 + usize::from(byte(data, 12) % 4);
    let weighted = byte(data, 13) % 2 == 0;
    let weights = partition(10_000, count, data, 14);
    let books: Vec<_> = (0..count).rev().map(|n| {
        let shares = partition(100, 2 + usize::from(byte(data, 30 + n) % 3), data, 40 + 10 * n);
        FrozenBook {
            book_id: n as i64 + 1,
            share_revision: 10 + n as i64,
            weight_bps: weighted.then_some(weights[n]),
            participants: shares.iter().enumerate().rev().map(|(i, &percent)| FrozenParticipant {
                user_id: i as i64 + 1, percent,
            }).collect(),
        }
    }).collect();
    let input = AttributionInputs {
        payment_id: 1, term_id: 2, gross_minor: gross, currency: "RUB".into(),
        policy_id: Some("synthetic-v1".into()),
        platform_fee_minor: Some(i64::try_from(i128::from(gross) * i128::from(byte(data, 11) % 101) / 100).unwrap()),
        weighting: Some(if weighted { BookWeighting::WeightedLargestRemainder } else { BookWeighting::LegacyEqualLast }),
        frozen_schedule_verified: true, allocation_basis_confirmed: true, books,
    };
    check_layer(&input);
    let mut rejected = input;
    match byte(data, 10) % 11 {
        0 => rejected.policy_id = None,
        1 => rejected.platform_fee_minor = None,
        2 => rejected.frozen_schedule_verified = false,
        3 => rejected.allocation_basis_confirmed = false,
        4 => rejected.books[0].book_id = rejected.books[1].book_id,
        5 => rejected.books[0].participants[0].percent = 0,
        6 => rejected.platform_fee_minor = Some(-1),
        7 => rejected.books[0].weight_bps = if weighted { None } else { Some(1) },
        8 => rejected.currency = "USD".into(),
        9 => rejected.term_id = 0,
        _ => rejected.books.clear(),
    }
    assert!(preview_layer_attribution(&rejected).is_err());
}

pub fn check_finance_allocation(data: &[u8]) {
    let gross = nonnegative(signed(data, 0));
    let fee = u16::from_le_bytes(word(data, 8));
    let count = 1 + usize::from(byte(data, 16) % 16);
    let shares: Vec<_> = partition(100, count, data, 17).into_iter().enumerate().rev()
        .map(|(i, weight)| RevenueShare { recipient_id: id(i as i64 + 1), share_percent: weight as u8 }).collect();
    let deadline = match byte(data, 40) % 3 { 0 => None, 1 => Some(0), _ => Some(nonnegative(signed(data, 41)).max(1)) };
    check_revenue(gross, fee, &shares, deadline);
    check_revenue(gross.max(1), fee % 10_001, &shares, deadline);
    let mut bad = shares.clone();
    match byte(data, 50) % 3 {
        0 => bad.clear(),
        1 => bad[0].share_percent = 0,
        _ => bad.push(bad[0]),
    }
    check_revenue(gross.max(1), fee % 10_001, &bad, Some(1));
    let version = String::from_utf8_lossy(data);
    let policy = RevenueAllocationPolicy::new(version.as_ref(), fee);
    let accepted = !version.is_empty() && version.len() <= 80
        && !version.chars().any(char::is_whitespace) && fee <= 10_000;
    assert_eq!(policy.is_ok(), accepted);
    layer_fixture(data, gross.max(1));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_finance_allocation_boundaries() {
        let equal = [
            RevenueShare { recipient_id: id(2), share_percent: 50 },
            RevenueShare { recipient_id: id(1), share_percent: 50 },
        ];
        for gross in [0, 1, 2, 3, 10_001, i64::MAX] {
            for fee in [0, 1, 4_999, 5_000, 9_999, 10_000, 10_001] {
                for deadline in [None, Some(-1), Some(0), Some(1), Some(i64::MAX)] {
                    check_revenue(gross, fee, &equal, deadline);
                }
            }
        }
        let hundred: Vec<_> = (1..=100).rev().map(|i| RevenueShare { recipient_id: id(i), share_percent: 1 }).collect();
        check_revenue(i64::MAX, 1, &hundred, Some(i64::MAX));
        for mode in 0..11 {
            let mut data = [0_u8; 100];
            data[10] = mode;
            for weighted in [0, 1] {
                data[13] = weighted;
                layer_fixture(&data, i64::MAX);
                layer_fixture(&data, 1);
            }
        }
        check_finance_allocation(&[0; 128]);
        check_finance_allocation(&[255; 128]);
    }
}
