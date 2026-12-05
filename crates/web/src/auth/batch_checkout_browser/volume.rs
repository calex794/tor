//! Native discount confirmation. All prices and revisions are rechecked
//! by the staged PostgreSQL settlement before a wallet can be debited.
use super::{money, shell};
use crate::pages;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fmt::Write};
use tor_accounts::services::security::generate_session_token;
use tor_commerce::{
    domain::{
        batch_checkout::{BatchChapterOffer, BatchPurchaseCommand, MAX_BATCH_CHAPTERS},
        batch_volume_discount::{
            VolumeCheckoutPreview, VolumeDiscountPolicy, VolumeDiscountQuote, VolumeDiscountScope,
            VolumeQuoteOffer,
        },
        money::{IdempotencyKey, MoneyMinor, WalletId},
    },
    repositories::checkout::SelectableBatchOffer,
};
use tor_contracts::paid_delivery::{ChapterVersionRef, PositiveId};

pub(super) use tor_commerce::domain::batch_volume_discount::MIN_VOLUME_CHAPTERS as MIN_CHAPTERS;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Scope {
    Account,
    Book,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Reviewed {
    book_id: i64,
    owner_id: i64,
    book_revision: i64,
    account_revision: i64,
    scope: Scope,
    percent: u8,
    total: i64,
    lines: Vec<[i64; 4]>,
}

impl Reviewed {
    fn from_preview(preview: &VolumeCheckoutPreview) -> Option<Self> {
        let policy = preview.quote.applied_policy?;
        Some(Self {
            book_id: preview.quote.book_id.get(),
            owner_id: preview.book_owner?.get(),
            book_revision: preview.book_revision,
            account_revision: preview.account_revision,
            scope: match policy.scope() {
                VolumeDiscountScope::Account(_) => Scope::Account,
                VolumeDiscountScope::Book(_) => Scope::Book,
            },
            percent: policy.percent(),
            total: preview.quote.total.get(),
            lines: preview
                .quote
                .lines
                .iter()
                .map(|line| {
                    [
                        line.edition.chapter_id.get(),
                        line.edition.version_id.get(),
                        line.list_price.get(),
                        line.charge.get(),
                    ]
                })
                .collect(),
        })
    }

    fn preview(self, route_book: i64) -> Option<VolumeCheckoutPreview> {
        if self.book_id != route_book
            || !(MIN_CHAPTERS..=MAX_BATCH_CHAPTERS).contains(&self.lines.len())
        {
            return None;
        }
        let book = PositiveId::new(self.book_id).ok()?;
        let owner = PositiveId::new(self.owner_id).ok()?;
        let (scope, revision) = match self.scope {
            Scope::Account => (VolumeDiscountScope::Account(owner), self.account_revision),
            Scope::Book => (VolumeDiscountScope::Book(book), self.book_revision),
        };
        let policy =
            VolumeDiscountPolicy::new(scope, PositiveId::new(revision).ok()?, self.percent).ok()?;
        let offers = self
            .lines
            .iter()
            .map(|[chapter, version, list, _]| {
                Some(VolumeQuoteOffer {
                    book_id: book,
                    offer: BatchChapterOffer {
                        edition: ChapterVersionRef {
                            chapter_id: PositiveId::new(*chapter).ok()?,
                            version_id: PositiveId::new(*version).ok()?,
                        },
                        expected_price: MoneyMinor::new(*list).ok()?,
                    },
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let quote = VolumeDiscountQuote::calculate(book, Some(owner), offers, Some(policy)).ok()?;
        if self.total != quote.total.get()
            || self
                .lines
                .iter()
                .zip(&quote.lines)
                .any(|(reviewed, actual)| {
                    reviewed
                        != &[
                            actual.edition.chapter_id.get(),
                            actual.edition.version_id.get(),
                            actual.list_price.get(),
                            actual.charge.get(),
                        ]
                })
        {
            return None;
        }
        Some(VolumeCheckoutPreview {
            quote,
            book_owner: Some(owner),
            book_revision: self.book_revision,
            account_revision: self.account_revision,
        })
    }
}

pub(super) fn confirm(
    book_id: i64,
    title: &str,
    csrf: &str,
    offers: &[SelectableBatchOffer],
    preview: &VolumeCheckoutPreview,
) -> Option<axum::response::Html<String>> {
    if preview.quote.book_id.get() != book_id || offers.len() != preview.quote.lines.len() {
        return None;
    }
    let mut rows = String::new();
    for line in &preview.quote.lines {
        let offer = offers.iter().find(|offer| {
            offer.chapter_id == line.edition.chapter_id.get()
                && offer.version_id == line.edition.version_id.get()
                && offer.price_minor == line.list_price.get()
        })?;
        write!(
            rows,
            "<li>Глава {}. {} — {}</li>",
            offer.chapter_no,
            pages::escape_html(&offer.title),
            money(line.charge.get()),
        )
        .ok()?;
    }
    let payload = serde_json::to_string(&Reviewed::from_preview(preview)?).ok()?;
    let total = money(preview.quote.total.get());
    let list = money(preview.quote.list_total.get());
    let savings = money(preview.quote.discount.get());
    let content = format!(
        r#"<h2>{}</h2><p>Выбрано глав: {}. Покупка выполняется только целиком.</p>
<ol>{rows}</ol><p>Без скидки: {list}. Скидка за покупку группы: {savings}.</p>
<p class="batch-purchase__total">Итого к списанию: {total}</p>
<form method="post" action="/me/books/{book_id}/buy-chapters">
<input type="hidden" name="step" value="commit_volume">
<input type="hidden" name="csrf_token" value="{}">
<input type="hidden" name="command_key" value="{}">
<input type="hidden" name="volume_quote" value="{}">
<button class="ui-button ui-button--primary" type="submit">Подтвердить покупку на {total}</button>
</form><p>Если условия, цена или редакция изменятся, списания не будет. Тогда проверьте выбор заново.</p>"#,
        pages::escape_html(title),
        offers.len(),
        pages::escape_html(csrf),
        generate_session_token(),
        pages::escape_html(&payload),
    );
    Some(shell("Подтверждение покупки со скидкой", book_id, &content))
}

pub(super) fn command(
    actor: i64,
    book_id: i64,
    fields: &HashMap<String, String>,
) -> Option<BatchPurchaseCommand> {
    if fields.len() != 4 || !fields.contains_key("csrf_token") {
        return None;
    }
    let raw = fields.get("volume_quote")?;
    if raw.len() > 8192 {
        return None;
    }
    let wire: Reviewed = serde_json::from_str(raw).ok()?;
    BatchPurchaseCommand::from_volume_preview(
        PositiveId::new(actor).ok()?,
        WalletId::new(actor).ok()?,
        wire.preview(book_id)?,
        IdempotencyKey::parse(fields.get("command_key")?).ok()?,
    )
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reviewed() -> Reviewed {
        Reviewed {
            book_id: 7,
            owner_id: 8,
            book_revision: 1,
            account_revision: 0,
            scope: Scope::Book,
            percent: 20,
            total: 800,
            lines: (1..=10).map(|id| [id, 100 + id, 100, 80]).collect(),
        }
    }

    fn form(wire: &Reviewed) -> HashMap<String, String> {
        HashMap::from([
            ("step".to_owned(), "commit_volume".to_owned()),
            ("csrf_token".to_owned(), "test".to_owned()),
            ("command_key".to_owned(), format!("{}8", "J".repeat(42))),
            (
                "volume_quote".to_owned(),
                serde_json::to_string(wire).unwrap(),
            ),
        ])
    }

    #[test]
    fn enot_native_volume_confirm_keeps_book_and_exact_charges() {
        let wire = reviewed();
        assert_eq!(command(9, 7, &form(&wire)).unwrap().total().get(), 800);
        assert!(command(9, 10, &form(&wire)).is_none());
        let mut cheaper = reviewed();
        cheaper.lines[0][3] = 79;
        assert!(command(9, 7, &form(&cheaper)).is_none());
        let mut forged = form(&wire);
        forged.insert("wallet_id".to_owned(), "88".to_owned());
        assert!(command(9, 7, &forged).is_none());
    }

    #[test]
    fn enot_native_volume_confirm_shows_net_and_escapes_titles() {
        let wire = reviewed();
        let offers: Vec<_> = wire
            .lines
            .iter()
            .map(|[chapter, version, price, _]| SelectableBatchOffer {
                chapter_id: *chapter,
                chapter_no: *chapter as i32,
                title: "<script>fixture</script>".to_owned(),
                version_id: *version,
                price_minor: *price,
            })
            .collect();
        let preview = wire.preview(7).unwrap();
        let html = confirm(7, "Книга", "csrf", &offers, &preview).unwrap().0;
        assert!(html.contains("Без скидки: 10,00 ₽. Скидка за покупку группы: 2,00 ₽."));
        assert!(html.contains("Итого к списанию: 8,00 ₽"));
        assert!(html.contains("Подтвердить покупку на 8,00 ₽"));
        assert!(html.contains("&lt;script&gt;fixture&lt;/script&gt;"));
        assert!(!html.contains("<script>fixture</script>"));
    }
}
