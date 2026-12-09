//! ENOT #1467: opt-in pricing for ten or more eligible paid chapters.
//! A pure quote: no offer publication, debit, ledger write or route.
use super::{
    apportionment::allocate,
    batch_checkout::{BatchChapterOffer, BatchCheckoutError, MAX_BATCH_CHAPTERS},
    money::MoneyMinor,
};
use tor_contracts::paid_delivery::{ChapterVersionRef, PositiveId};

pub const MIN_VOLUME_CHAPTERS: usize = 10;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VolumeDiscountScope {
    Account(PositiveId),
    Book(PositiveId),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VolumeDiscountPolicy {
    scope: VolumeDiscountScope,
    revision: PositiveId,
    percent: u8,
}

impl VolumeDiscountPolicy {
    pub fn new(
        scope: VolumeDiscountScope,
        revision: PositiveId,
        percent: u8,
    ) -> Result<Self, BatchCheckoutError> {
        if !(1..=99).contains(&percent) {
            return Err(BatchCheckoutError::InvalidBatch);
        }
        Ok(Self {
            scope,
            revision,
            percent,
        })
    }

    pub fn scope(self) -> VolumeDiscountScope {
        self.scope
    }

    pub fn revision(self) -> PositiveId {
        self.revision
    }

    pub fn percent(self) -> u8 {
        self.percent
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VolumeQuoteOffer {
    pub book_id: PositiveId,
    pub offer: BatchChapterOffer,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VolumeQuoteLine {
    pub edition: ChapterVersionRef,
    pub list_price: MoneyMinor,
    pub charge: MoneyMinor,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VolumeDiscountQuote {
    pub book_id: PositiveId,
    pub lines: Vec<VolumeQuoteLine>,
    pub list_total: MoneyMinor,
    pub discount: MoneyMinor,
    pub total: MoneyMinor,
    pub applied_policy: Option<VolumeDiscountPolicy>,
}

/// Both revisions are bound, even when the book overrides the account.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VolumeCheckoutPreview {
    pub quote: VolumeDiscountQuote,
    pub book_owner: Option<PositiveId>,
    pub book_revision: i64,
    pub account_revision: i64,
}

impl VolumeDiscountQuote {
    /// The caller supplies only eligible unowned editions from an authoritative
    /// Book snapshot. A future checkout must lock and recheck that snapshot.
    pub fn calculate(
        book_id: PositiveId,
        locked_book_owner: Option<PositiveId>,
        mut offers: Vec<VolumeQuoteOffer>,
        policy: Option<VolumeDiscountPolicy>,
    ) -> Result<Self, BatchCheckoutError> {
        if !(2..=MAX_BATCH_CHAPTERS).contains(&offers.len()) {
            return Err(BatchCheckoutError::InvalidBatch);
        }
        if offers.iter().any(|line| line.book_id != book_id) {
            return Err(BatchCheckoutError::MixedBooks);
        }
        if let Some(policy) = policy {
            let matches_scope = match policy.scope() {
                VolumeDiscountScope::Account(owner) => Some(owner) == locked_book_owner,
                VolumeDiscountScope::Book(book) => book == book_id,
            };
            if !matches_scope {
                return Err(BatchCheckoutError::InvalidBatch);
            }
        }
        offers.sort_by_key(|line| line.offer.edition.chapter_id.get());
        if offers
            .windows(2)
            .any(|pair| pair[0].offer.edition.chapter_id == pair[1].offer.edition.chapter_id)
            || offers
                .iter()
                .any(|line| line.offer.expected_price.get() < 1)
        {
            return Err(BatchCheckoutError::InvalidBatch);
        }

        let zero = MoneyMinor::new(0).expect("zero is valid");
        let list_total = offers.iter().try_fold(zero, |total, line| {
            total
                .checked_add(line.offer.expected_price)
                .map_err(|_| BatchCheckoutError::InvalidBatch)
        })?;
        let applied_policy = policy.filter(|_| offers.len() >= MIN_VOLUME_CHAPTERS);
        let mut discounts = vec![0; offers.len()];
        if let Some(policy) = applied_policy {
            // Each entitlement still costs at least one minor unit. Split the
            // available savings by capacity, breaking remainder ties by ID.
            let count =
                i64::try_from(offers.len()).map_err(|_| BatchCheckoutError::InvalidBatch)?;
            let capacity = list_total
                .get()
                .checked_sub(count)
                .ok_or(BatchCheckoutError::InvalidBatch)?;
            let nominal = i128::from(list_total.get()) * i128::from(policy.percent()) / 100;
            let pool = i64::try_from(nominal)
                .map_err(|_| BatchCheckoutError::InvalidBatch)?
                .min(capacity);
            if pool > 0 {
                let weights: Vec<(i64, i64)> = offers
                    .iter()
                    .filter(|line| line.offer.expected_price.get() > 1)
                    .map(|line| {
                        (
                            line.offer.edition.chapter_id.get(),
                            line.offer.expected_price.get() - 1,
                        )
                    })
                    .collect();
                let shares = allocate(pool, &weights, i128::from(capacity))
                    .ok_or(BatchCheckoutError::InvalidBatch)?;
                let mut used = shares.into_iter();
                for (line, discount) in offers.iter().zip(&mut discounts) {
                    if line.offer.expected_price.get() > 1 {
                        *discount = used.next().ok_or(BatchCheckoutError::InvalidBatch)?;
                    }
                }
            }
        }

        let mut total = zero;
        let mut lines = Vec::with_capacity(offers.len());
        for (line, discount) in offers.into_iter().zip(discounts) {
            let list_price = line.offer.expected_price;
            let charge = MoneyMinor::new(list_price.get() - discount)
                .map_err(|_| BatchCheckoutError::InvalidBatch)?;
            if charge.get() < 1 || charge.get() > list_price.get() {
                return Err(BatchCheckoutError::InvalidBatch);
            }
            total = total
                .checked_add(charge)
                .map_err(|_| BatchCheckoutError::InvalidBatch)?;
            lines.push(VolumeQuoteLine {
                edition: line.offer.edition,
                list_price,
                charge,
            });
        }
        let discount = list_total
            .checked_sub(total)
            .map_err(|_| BatchCheckoutError::InvalidBatch)?;
        Ok(Self {
            book_id,
            lines,
            list_total,
            discount,
            total,
            applied_policy,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: i64) -> PositiveId {
        PositiveId::new(n).unwrap()
    }

    fn offers(prices: &[i64]) -> Vec<VolumeQuoteOffer> {
        prices
            .iter()
            .enumerate()
            .map(|(index, amount)| VolumeQuoteOffer {
                book_id: id(2),
                offer: BatchChapterOffer {
                    edition: ChapterVersionRef {
                        chapter_id: id(index as i64 + 1),
                        version_id: id(index as i64 + 200),
                    },
                    expected_price: MoneyMinor::new(*amount).unwrap(),
                },
            })
            .collect()
    }

    fn policy(percent: u8) -> VolumeDiscountPolicy {
        VolumeDiscountPolicy::new(VolumeDiscountScope::Book(id(2)), id(3), percent).unwrap()
    }

    fn quote(
        prices: &[i64],
        policy: Option<VolumeDiscountPolicy>,
    ) -> Result<VolumeDiscountQuote, BatchCheckoutError> {
        VolumeDiscountQuote::calculate(id(2), Some(id(4)), offers(prices), policy)
    }

    #[test]
    fn enot_volume_quote_requires_ten_paid_offers_and_opt_in() {
        let term = policy(10);
        assert_eq!(quote(&[100; 9], Some(term)).unwrap().total.get(), 900);
        assert_eq!(quote(&[100; 10], None).unwrap().total.get(), 1000);
        let ten = quote(&[100; 10], Some(term)).unwrap();
        assert_eq!(ten.applied_policy, Some(term));
        assert_eq!(
            (ten.list_total.get(), ten.discount.get(), ten.total.get()),
            (1000, 100, 900)
        );
        assert!(ten.lines.iter().all(|line| line.charge.get() == 90));
        assert_eq!(term.revision(), id(3));
        assert_eq!(
            quote(
                &[100, 100, 100, 100, 100, 100, 100, 100, 100, 0],
                Some(term)
            ),
            Err(BatchCheckoutError::InvalidBatch)
        );
    }

    #[test]
    fn enot_volume_quote_conserves_minor_units_and_positive_line_amounts() {
        let tiny = quote(&[1; 10], Some(policy(99))).unwrap();
        assert_eq!((tiny.discount.get(), tiny.total.get()), (0, 10));
        let uneven = [1, 1, 1, 1, 1, 1, 2, 2, 15, 73];
        for percent in 1..=99 {
            let quote = quote(&uneven, Some(policy(percent))).unwrap();
            let wanted = (98 * i64::from(percent) / 100).min(88);
            assert_eq!(quote.discount.get(), wanted);
            assert_eq!(quote.total.get(), 98 - wanted);
            assert_eq!(
                quote
                    .lines
                    .iter()
                    .map(|line| line.charge.get())
                    .sum::<i64>(),
                quote.total.get()
            );
            assert!(quote.lines.iter().all(|line| {
                line.charge.get() >= 1 && line.charge.get() <= line.list_price.get()
            }));
        }
        let max = quote(&[i64::MAX - 9, 1, 1, 1, 1, 1, 1, 1, 1, 1], Some(policy(99))).unwrap();
        assert_eq!(max.list_total.get(), i64::MAX);
        assert_eq!(
            quote(&[i64::MAX, 1], None),
            Err(BatchCheckoutError::InvalidBatch)
        );
    }

    #[test]
    fn enot_volume_quote_preserves_charge_at_batch_limit() {
        let max = quote(&[100; MAX_BATCH_CHAPTERS], Some(policy(99))).unwrap();
        let count = i64::try_from(MAX_BATCH_CHAPTERS).unwrap();
        assert_eq!(max.list_total.get(), count * 100);
        assert_eq!(max.discount.get(), count * 99);
        assert_eq!(max.total.get(), count);
        assert!(max.lines.iter().all(|line| line.charge.get() == 1));
        assert_eq!(
            quote(&[100; MAX_BATCH_CHAPTERS + 1], Some(policy(99))),
            Err(BatchCheckoutError::InvalidBatch)
        );
    }

    #[test]
    fn enot_volume_quote_order_is_canonical_and_refuses_foreign_inputs() {
        let term =
            VolumeDiscountPolicy::new(VolumeDiscountScope::Account(id(4)), id(8), 13).unwrap();
        let wanted = quote(&[7; 10], Some(term)).unwrap();
        assert_eq!(wanted.discount.get(), 9);
        let mut reversed = offers(&[7; 10]);
        reversed.reverse();
        assert_eq!(
            VolumeDiscountQuote::calculate(id(2), Some(id(4)), reversed.clone(), Some(term)),
            Ok(wanted)
        );
        assert_eq!(
            VolumeDiscountQuote::calculate(id(2), Some(id(5)), reversed.clone(), Some(term)),
            Err(BatchCheckoutError::InvalidBatch)
        );
        reversed[0].book_id = id(9);
        assert_eq!(
            VolumeDiscountQuote::calculate(id(2), Some(id(4)), reversed, Some(term)),
            Err(BatchCheckoutError::MixedBooks)
        );
        let mut duplicate = offers(&[7; 10]);
        duplicate[0] = duplicate[1];
        assert_eq!(
            VolumeDiscountQuote::calculate(id(2), Some(id(4)), duplicate, Some(term)),
            Err(BatchCheckoutError::InvalidBatch)
        );
    }
}
