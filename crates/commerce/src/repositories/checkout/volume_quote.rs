//! Read-only D/S035 quote. The wallet and settlement paths do not call it yet.
use super::{batch::selectable_batch_offers_in, PgCheckout};
use crate::domain::{
    batch_checkout::{BatchChapterOffer, BatchCheckoutError, MAX_BATCH_CHAPTERS},
    batch_volume_discount::{
        VolumeCheckoutPreview, VolumeDiscountPolicy, VolumeDiscountQuote, VolumeDiscountScope,
        VolumeQuoteOffer,
    },
    money::{CheckoutError, MoneyMinor},
};
use sqlx::{Postgres, Row, Transaction};
use tor_contracts::paid_delivery::{ChapterVersionRef, PositiveId};

fn unavailable(_: sqlx::Error) -> BatchCheckoutError {
    CheckoutError::Unavailable.into()
}

fn positive(raw: i64) -> Result<PositiveId, BatchCheckoutError> {
    PositiveId::new(raw).map_err(|_| CheckoutError::Unavailable.into())
}

impl PgCheckout {
    /// Resolve only currently eligible, unowned, exact paid editions.
    /// This prepares metadata, never a payment, wallet lock or sale fact.
    pub async fn preview_batch_volume_discount(
        &self,
        actor: PositiveId,
        book: PositiveId,
        selected: &[i64],
    ) -> Result<VolumeCheckoutPreview, BatchCheckoutError> {
        if !(2..=MAX_BATCH_CHAPTERS).contains(&selected.len()) || selected.iter().any(|id| *id < 1)
        {
            return Err(BatchCheckoutError::InvalidBatch);
        }
        let mut ids = selected.to_vec();
        ids.sort_unstable();
        if ids.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(BatchCheckoutError::InvalidBatch);
        }

        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        let quote = preview_under_lock(
            &mut tx,
            actor,
            book,
            &ids,
            self.creator_posting_enabled,
            false,
        )
        .await?;
        tx.commit().await.map_err(unavailable)?;
        Ok(quote)
    }
}

/// In a settlement transaction, freeze the account policy after the book.
/// Advisory keys also cover the first account preference insert, not just
/// updates to an already-existing preference row.
pub(super) async fn preview_under_lock(
    tx: &mut Transaction<'_, Postgres>,
    actor: PositiveId,
    book: PositiveId,
    ids: &[i64],
    creator_posting_enabled: bool,
    check_payment_fence: bool,
) -> Result<VolumeCheckoutPreview, BatchCheckoutError> {
    let locked: Option<Option<i64>> = sqlx::query_scalar(
        "SELECT b.owner_user_id FROM books b
         WHERE b.id=$1 AND tor_book_direct_current_eligible(b.id,b.visibility,b.lifecycle_status,b.lifecycle_revision,b.owner_user_id)
           AND b.visibility_status='active' AND NOT b.is_deleted AND NOT b.admin_hold FOR SHARE",
    )
    .bind(book.get())
    .fetch_optional(&mut **tx)
    .await
    .map_err(unavailable)?;
    let locked_owner = locked.ok_or(CheckoutError::Inaccessible)?;
    if let Some(owner) = locked_owner.filter(|_| check_payment_fence) {
        sqlx::query(
            "SELECT pg_advisory_xact_lock_shared(
                hashtextextended('tor.s035.volume_policy:' || $1::bigint::text,0))",
        )
        .bind(owner)
        .execute(&mut **tx)
        .await
        .map_err(unavailable)?;
    }
    let row = sqlx::query(
        "SELECT b.owner_user_id,b.batch_discount_override_percent,b.batch_discount_revision,
                COALESCE(a.batch_discount_percent,0::smallint) AS account_percent,
                COALESCE(a.batch_discount_revision,0) AS account_revision
         FROM books b LEFT JOIN author_chapter_price_defaults a ON a.user_id=b.owner_user_id
         WHERE b.id=$1",
    )
    .bind(book.get())
    .fetch_one(&mut **tx)
    .await
    .map_err(unavailable)?;
    let owner: Option<i64> = row.try_get("owner_user_id").map_err(unavailable)?;
    let owner = owner.map(positive).transpose()?;
    let book_revision: i64 = row
        .try_get("batch_discount_revision")
        .map_err(unavailable)?;
    let account_revision: i64 = row.try_get("account_revision").map_err(unavailable)?;
    let override_percent: Option<i16> = row
        .try_get("batch_discount_override_percent")
        .map_err(unavailable)?;
    let account_percent: i16 = row.try_get("account_percent").map_err(unavailable)?;
    let policy = match (owner, override_percent) {
        (Some(_), Some(percent)) if percent > 0 => Some(VolumeDiscountPolicy::new(
            VolumeDiscountScope::Book(book),
            positive(book_revision)?,
            u8::try_from(percent).map_err(|_| CheckoutError::Unavailable)?,
        )?),
        (Some(owner), None) if account_percent > 0 => Some(VolumeDiscountPolicy::new(
            VolumeDiscountScope::Account(owner),
            positive(account_revision)?,
            u8::try_from(account_percent).map_err(|_| CheckoutError::Unavailable)?,
        )?),
        _ => None,
    };
    let available = selectable_batch_offers_in(
        &mut **tx,
        actor.get(),
        book.get(),
        creator_posting_enabled,
        Some(ids),
    )
    .await?;
    if available.len() != ids.len() {
        return Err(CheckoutError::Inaccessible.into());
    }
    let offers = available
        .into_iter()
        .map(|line| {
            Ok(VolumeQuoteOffer {
                book_id: book,
                offer: BatchChapterOffer {
                    edition: ChapterVersionRef {
                        chapter_id: positive(line.chapter_id)?,
                        version_id: positive(line.version_id)?,
                    },
                    expected_price: MoneyMinor::new(line.price_minor)
                        .map_err(|_| CheckoutError::Unavailable)?,
                },
            })
        })
        .collect::<Result<Vec<_>, BatchCheckoutError>>()?;
    let quote = VolumeDiscountQuote::calculate(book, owner, offers, policy)?;
    Ok(VolumeCheckoutPreview {
        quote,
        book_owner: owner,
        book_revision,
        account_revision,
    })
}
