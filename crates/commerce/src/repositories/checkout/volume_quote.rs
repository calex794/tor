//! Read-only D/S035 quote. The wallet and settlement paths do not call it yet.
use super::{batch::selectable_batch_offers_in, PgCheckout};
use crate::domain::{
    batch_checkout::{BatchChapterOffer, BatchCheckoutError, MAX_BATCH_CHAPTERS},
    batch_volume_discount::{
        VolumeDiscountPolicy, VolumeDiscountQuote, VolumeDiscountScope, VolumeQuoteOffer,
    },
    money::{CheckoutError, MoneyMinor},
};
use sqlx::Row;
use tor_contracts::paid_delivery::{ChapterVersionRef, PositiveId};

/// Both revisions are bound, even when the book overrides the account.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VolumeCheckoutPreview {
    pub quote: VolumeDiscountQuote,
    pub book_owner: Option<PositiveId>,
    pub book_revision: i64,
    pub account_revision: i64,
}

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
        let locked: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM books WHERE id=$1 AND visibility='public' AND visibility_status='active'
             AND lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
             AND NOT is_deleted AND NOT admin_hold FOR SHARE",
        )
        .bind(book.get())
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        locked.ok_or(CheckoutError::Inaccessible)?;
        let row = sqlx::query(
            "SELECT b.owner_user_id,b.batch_discount_override_percent,b.batch_discount_revision,
                    COALESCE(a.batch_discount_percent,0::smallint) AS account_percent,
                    COALESCE(a.batch_discount_revision,0) AS account_revision
             FROM books b LEFT JOIN author_chapter_price_defaults a ON a.user_id=b.owner_user_id
             WHERE b.id=$1",
        )
        .bind(book.get())
        .fetch_one(&mut *tx)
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
            &mut *tx,
            actor.get(),
            book.get(),
            self.creator_posting_enabled,
            Some(&ids),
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
        tx.commit().await.map_err(unavailable)?;
        Ok(VolumeCheckoutPreview {
            quote,
            book_owner: owner,
            book_revision,
            account_revision,
        })
    }
}
