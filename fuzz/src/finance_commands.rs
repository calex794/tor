//! Actual money, command and quote APIs; reference values never touch SQL.
use std::collections::BTreeSet;
use tor_commerce::{
    domain::{
        batch_checkout::{BatchChapterOffer, BatchPurchaseCommand},
        batch_volume_discount::{
            VolumeCheckoutPreview, VolumeDiscountPolicy, VolumeDiscountQuote, VolumeDiscountScope,
            VolumeQuoteOffer,
        },
        layers::{LayerCheckoutCommand, LayerError},
        money::{EntitlementId, IdempotencyKey, LedgerDelta, MoneyError, MoneyMinor, PurchaseCommand,
            PurchaseId, WalletId},
    },
    repositories::refund_preflight::{SwapQuoteError, checked_swap_delta},
};
use tor_contracts::paid_delivery::ChapterVersionRef;
use tor_storage::services::crypto::sha256_bytes;
use crate::finance_model::{byte, id, minor, nonnegative, reference_apportion, signed, word};

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn expected_minor(value: i128) -> Result<i64, MoneyError> {
    let amount = i64::try_from(value).map_err(|_| MoneyError::Overflow)?;
    if amount < 0 { Err(MoneyError::NegativePrice) } else { Ok(amount) }
}

fn check_arithmetic(a: i64, b: i64, balance: i64, micros: i128) {
    for value in [a, b, balance] {
        assert_eq!(MoneyMinor::new(value).map(|x| x.get()), expected_minor(i128::from(value)));
        assert_eq!(WalletId::new(value).map(|x| x.get()).ok(), (value > 0).then_some(value));
        assert_eq!(PurchaseId::new(value).map(|x| x.get()).ok(), (value > 0).then_some(value));
        assert_eq!(EntitlementId::new(value).map(|x| x.get()).ok(), (value > 0).then_some(value));
        assert_eq!(LedgerDelta::new(value).get(), value);
        if value >= 0 {
            assert_eq!(minor(value).to_rub_micros(), i128::from(value) * 10_000);
            assert_eq!(MoneyMinor::from_rub_micros_exact(i128::from(value) * 10_000), Ok(minor(value)));
        }
    }
    assert_eq!(LedgerDelta::new(a).checked_add(LedgerDelta::new(b)).map(|x| x.get()),
        i64::try_from(i128::from(a) + i128::from(b)).map_err(|_| MoneyError::Overflow));
    let x = nonnegative(a);
    let y = nonnegative(b);
    assert_eq!(minor(x).checked_add(minor(y)).map(|x| x.get()), expected_minor(i128::from(x) + i128::from(y)));
    assert_eq!(minor(x).checked_sub(minor(y)).map(|x| x.get()), expected_minor(i128::from(x) - i128::from(y)));
    for raw in [micros, i128::from(a) * 10_000, i128::from(a) * 10_000 + 1] {
        let expected = if raw % 10_000 != 0 { Err(MoneyError::FractionalMinor) }
            else { expected_minor(raw / 10_000) };
        assert_eq!(MoneyMinor::from_rub_micros_exact(raw).map(|x| x.get()), expected);
    }
    for (source, target, funds) in [(a, b, balance), (x.max(1), y.max(1), nonnegative(balance))] {
        let expected = if source <= 0 || target <= 0 || funds < 0 {
            Err(SwapQuoteError::InvalidMoney)
        } else {
            let delta = i128::from(target) - i128::from(source);
            if delta > i128::from(funds) { Err(SwapQuoteError::InsufficientBalance) }
            else { Ok(i64::try_from(delta).unwrap()) }
        };
        assert_eq!(checked_swap_delta(source, target, funds), expected);
    }
}

fn key_expected(text: &str) -> bool {
    let digits: Option<Vec<_>> = text.bytes().map(|b| ALPHABET.iter().position(|&x| x == b)).collect();
    digits.is_some_and(|d| d.len() == 43 && d[42] % 4 == 0)
}

fn check_key(text: &str) {
    let result = IdempotencyKey::parse(text);
    assert_eq!(result.is_ok(), key_expected(text));
    if let Ok(key) = result { assert_eq!(key.as_str(), text); }
}

fn encoded_key(raw: [u8; 32]) -> IdempotencyKey {
    let mut output = String::new();
    for digit in 0..43 {
        let mut value = 0;
        for shift in 0..6 {
            let bit = digit * 6 + shift;
            value = (value << 1) | if bit < 256 {
                usize::from((raw[bit / 8] >> (7 - bit % 8)) & 1)
            } else { 0 };
        }
        output.push(char::from(ALPHABET[value]));
    }
    check_key(&output);
    let mut wrong = output.as_bytes().to_vec();
    let last = ALPHABET.iter().position(|&x| x == wrong[42]).unwrap();
    wrong[42] = ALPHABET[last + 1];
    let wrong = String::from_utf8(wrong).unwrap();
    assert!(IdempotencyKey::parse(&wrong).is_err());
    assert!(IdempotencyKey::parse(&format!("{output}=")).is_err());
    IdempotencyKey::parse(&output).expect("canonical 32-byte encoding")
}

fn edition(chapter: i64, version: i64) -> ChapterVersionRef {
    ChapterVersionRef { chapter_id: id(chapter), version_id: id(version) }
}

fn intent_digest(tag: &[u8], values: &[i64]) -> [u8; 32] {
    let mut bytes = tag.to_vec();
    for &value in values { bytes.extend_from_slice(&value.to_be_bytes()); }
    sha256_bytes(&bytes)
}

fn check_purchase(actor: i64, wallet: i64, pinned: ChapterVersionRef, price: i64, key: &IdempotencyKey) {
    let result = PurchaseCommand::new(id(actor), WalletId::new(wallet).unwrap(), pinned, minor(price), key.clone());
    if actor != wallet {
        assert_eq!(result, Err(MoneyError::InvalidWalletOwner));
    } else if price == 0 {
        assert_eq!(result, Err(MoneyError::NegativePrice));
    } else {
        let command = result.unwrap();
        assert_eq!(command.actor_id, id(actor));
        assert_eq!(command.wallet_id.get(), wallet);
        assert_eq!(command.edition, pinned);
        assert_eq!(command.expected_price.get(), price);
        assert_eq!(&command.idempotency_key, key);
        let expected = intent_digest(b"tor.chapter.purchase.v1",
            &[actor, wallet, pinned.chapter_id.get(), pinned.version_id.get(), price]);
        assert_eq!(command.canonical_request_sha256, expected);
        let alternate = IdempotencyKey::parse(&"A".repeat(43)).unwrap();
        let same = PurchaseCommand::new(id(actor), WalletId::new(wallet).unwrap(), pinned, minor(price), alternate).unwrap();
        assert_eq!(same.canonical_request_sha256, expected);
    }
    let layer = LayerCheckoutCommand {
        actor: id(actor), wallet: WalletId::new(wallet).unwrap(),
        layer: pinned.chapter_id, version: pinned.version_id, offer: id(1),
        expected_price: minor(price), key: key.clone(),
    };
    assert_eq!(layer.validate(), if actor == wallet && price > 0 { Ok(()) } else { Err(LayerError::Invalid) });
}

fn check_batch(actor: i64, wallet: i64, offers: &[BatchChapterOffer], key: &IdempotencyKey) {
    let ids: BTreeSet<_> = offers.iter().map(|x| x.edition.chapter_id.get()).collect();
    let total: i128 = offers.iter().map(|x| i128::from(x.expected_price.get())).sum();
    let valid = actor == wallet && (2..=20).contains(&offers.len()) && ids.len() == offers.len()
        && offers.iter().all(|x| x.expected_price.get() > 0) && total <= i128::from(i64::MAX);
    let actual = BatchPurchaseCommand::new(id(actor), WalletId::new(wallet).unwrap(), offers.to_vec(), key.clone());
    assert_eq!(actual.is_ok(), valid);
    if let Ok(command) = actual {
        let mut ordered = offers.to_vec();
        ordered.sort_unstable_by_key(|x| x.edition.chapter_id.get());
        assert_eq!(command.offers(), ordered.as_slice());
        assert_eq!(command.total().get(), i64::try_from(total).unwrap());
        assert_eq!(command.actor(), id(actor));
        assert_eq!(command.wallet().get(), wallet);
        assert_eq!(command.key(), key);
        assert!(command.volume_preview().is_none());
        let mut fields = vec![actor, wallet, ordered.len() as i64];
        for (index, offer) in ordered.iter().enumerate() {
            fields.extend([offer.edition.chapter_id.get(), offer.edition.version_id.get(), offer.expected_price.get()]);
            assert_eq!(command.paid_price_at(index), offer.expected_price);
        }
        assert_eq!(*command.request_sha256(), intent_digest(b"tor.chapter.batch.v1", &fields));
        let reversed = BatchPurchaseCommand::new(id(actor), WalletId::new(wallet).unwrap(),
            offers.iter().rev().copied().collect(), key.clone()).unwrap();
        assert_eq!(command.request_sha256(), reversed.request_sha256());
        assert_eq!(command.offers(), reversed.offers());
    }
}

fn check_volume(data: &[u8], key: &IdempotencyKey) {
    let count = 2 + usize::from(byte(data, 0) % 19);
    let percent = 1 + byte(data, 1) % 99;
    let book = id(12);
    let owner = id(11);
    let revision = id(4);
    let scope = if byte(data, 2) % 2 == 0 { VolumeDiscountScope::Book(book) }
        else { VolumeDiscountScope::Account(owner) };
    let policy = VolumeDiscountPolicy::new(scope, revision, percent).unwrap();
    let offers: Vec<_> = (1..=count).rev().map(|n| VolumeQuoteOffer {
        book_id: book,
        offer: BatchChapterOffer {
            edition: edition(n as i64, 100 + n as i64),
            expected_price: minor(1 + i64::from(byte(data, 3 + n))),
        },
    }).collect();
    let plain: Vec<_> = offers.iter().map(|x| x.offer).collect();
    let quote = VolumeDiscountQuote::calculate(book, Some(owner), offers.clone(), Some(policy)).unwrap();
    let total: i64 = plain.iter().map(|x| x.expected_price.get()).sum();
    let capacity = total - count as i64;
    let saving = if count >= 10 {
        i64::try_from((i128::from(total) * i128::from(percent) / 100).min(i128::from(capacity))).unwrap()
    } else { 0 };
    assert_eq!(quote.list_total.get(), total);
    assert_eq!(quote.discount.get(), saving);
    assert_eq!(quote.total.get(), total - saving);
    assert_eq!(quote.applied_policy, (count >= 10).then_some(policy));
    assert_eq!(quote.lines.len(), count);
    assert_eq!(quote.book_id, book);
    let weights: Vec<_> = plain.iter().filter_map(|x| {
        let weight = x.expected_price.get() - 1;
        (weight > 0).then_some((x.edition.chapter_id.get(), weight))
    }).collect();
    let split = if saving == 0 { Vec::new() } else { reference_apportion(saving, &weights, i128::from(capacity)) };
    for (index, line) in quote.lines.iter().enumerate() {
        let original = plain[count - 1 - index];
        let discount = split.iter().find(|x| x.0 == original.edition.chapter_id.get()).map_or(0, |x| x.1);
        assert_eq!(line.edition, original.edition);
        assert_eq!(line.list_price, original.expected_price);
        assert_eq!(line.charge.get(), original.expected_price.get() - discount);
        assert!((1..=line.list_price.get()).contains(&line.charge.get()));
    }
    let reverse = VolumeDiscountQuote::calculate(book, Some(owner), offers.iter().rev().copied().collect(), Some(policy)).unwrap();
    assert_eq!(quote, reverse);
    let mut mixed = offers.clone();
    mixed[0].book_id = id(13);
    assert!(VolumeDiscountQuote::calculate(book, Some(owner), mixed, Some(policy)).is_err());
    let wrong = VolumeDiscountPolicy::new(VolumeDiscountScope::Book(id(13)), revision, percent).unwrap();
    assert!(VolumeDiscountQuote::calculate(book, Some(owner), offers, Some(wrong)).is_err());
    let (book_revision, account_revision, source) = match scope {
        VolumeDiscountScope::Book(_) => (4_i64, 7_i64, 2_i64),
        VolumeDiscountScope::Account(_) => (7_i64, 4_i64, 1_i64),
    };
    let preview = VolumeCheckoutPreview { quote: quote.clone(), book_owner: Some(owner), book_revision, account_revision };
    let wallet = WalletId::new(11).unwrap();
    let command = BatchPurchaseCommand::from_volume_preview(owner, wallet, preview.clone(), key.clone());
    assert_eq!(command.is_ok(), saving > 0);
    if let Ok(command) = command {
        let legacy = BatchPurchaseCommand::new(owner, wallet, plain, key.clone()).unwrap();
        let mut bytes = b"tor.chapter.batch.volume.v1".to_vec();
        bytes.extend_from_slice(legacy.request_sha256());
        for v in [book.get(), owner.get(), book_revision, account_revision, source, i64::from(percent), total - saving] {
            bytes.extend_from_slice(&v.to_be_bytes());
        }
        for (index, line) in quote.lines.iter().enumerate() {
            bytes.extend_from_slice(&line.charge.get().to_be_bytes());
            assert_eq!(command.paid_price_at(index), line.charge);
        }
        assert_eq!(*command.request_sha256(), sha256_bytes(&bytes));
        assert_eq!(command.total(), quote.total);
        assert_eq!(command.volume_preview(), Some(&preview));
        let mut stale = preview.clone();
        if source == 1 { stale.account_revision += 1; } else { stale.book_revision += 1; }
        assert!(BatchPurchaseCommand::from_volume_preview(owner, wallet, stale, key.clone()).is_err());
        let mut changed = preview;
        changed.quote.lines[0].charge = minor(0);
        assert!(BatchPurchaseCommand::from_volume_preview(owner, wallet, changed, key.clone()).is_err());
    }
}

pub fn check_finance_commands(data: &[u8]) {
    let a = signed(data, 0);
    let b = signed(data, 8);
    let c = signed(data, 16);
    check_arithmetic(a, b, c, i128::from_le_bytes(word(data, 24)));
    check_key(&String::from_utf8_lossy(data));
    let key = encoded_key(word(data, 0));
    let actor = nonnegative(a).max(1);
    let other = if actor == 1 { 2 } else { 1 };
    let pinned = edition(nonnegative(b).max(1), nonnegative(c).max(1));
    check_purchase(actor, actor, pinned, nonnegative(c).max(1), &key);
    check_purchase(actor, other, pinned, nonnegative(c), &key);
    check_purchase(actor, actor, pinned, 0, &key);
    let count = usize::from(byte(data, 40) % 22);
    let offers: Vec<_> = (1..=count).rev().map(|n| BatchChapterOffer {
        edition: edition(if byte(data, 41) % 4 == 0 { 1 } else { n as i64 }, 101 + n as i64),
        expected_price: minor(match byte(data, 42 + n) % 5 {
            0 => 0, 1 => i64::MAX, 2 => nonnegative(signed(data, 64 + 8 * n)),
            _ => 1 + i64::from(byte(data, 42 + n)),
        }),
    }).collect();
    check_batch(actor, actor, &offers, &key);
    check_batch(actor, other, &offers, &key);
    let valid: Vec<_> = (1..=2 + count % 19).rev().map(|n| BatchChapterOffer {
        edition: edition(n as i64, 100 + n as i64), expected_price: minor(1 + i64::from(byte(data, n))),
    }).collect();
    check_batch(actor, actor, &valid, &key);
    check_volume(data, &key);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_finance_command_boundaries() {
        let values = [i64::MIN, -1, 0, 1, i64::MAX];
        for a in values { for b in values {
            check_arithmetic(a, b, 0, i128::MAX);
            check_arithmetic(a, b, i64::MAX, i128::MIN);
        }}
        for tail in ALPHABET {
            check_key(&format!("{}{}", "A".repeat(42), char::from(*tail)));
        }
        let key = encoded_key([0xff; 32]);
        for count in [0, 1, 2, 20, 21] {
            let offers: Vec<_> = (1..=count).map(|n| BatchChapterOffer {
                edition: edition(n, n), expected_price: minor(1),
            }).collect();
            check_batch(1, 1, &offers, &key);
        }
        check_batch(1, 1, &[
            BatchChapterOffer { edition: edition(1, 1), expected_price: minor(i64::MAX) },
            BatchChapterOffer { edition: edition(2, 1), expected_price: minor(1) },
        ], &key);
        for count in [2_u8, 9, 10, 20] {
            for percent in [1_u8, 50, 99] {
                let mut data = [1_u8; 32];
                data[0] = count - 2;
                data[1] = percent - 1;
                check_volume(&data, &key);
                data[2] = 0;
                check_volume(&data, &key);
            }
        }
        check_finance_commands(&[0; 128]);
        check_finance_commands(&[255; 128]);
    }
}
