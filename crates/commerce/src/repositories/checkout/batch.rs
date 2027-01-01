//! D/S035: atomic multi-chapter purchase on the canonical wallet ledger.
//! A single PostgreSQL commit owns all grants, debits, provenance and replay.
use super::{receipt, PgCheckout};
use crate::domain::{
    batch_checkout::{BatchCheckoutError, BatchPurchaseCommand, BatchPurchaseReceipt},
    batch_volume_discount::VolumeDiscountScope,
    money::{CheckoutError, PurchaseReceipt},
};
use sqlx::Row;
use tor_contracts::auth::UserId;

#[derive(Clone, Debug)]
pub struct SelectableBatchOffer {
    pub chapter_id: i64,
    pub chapter_no: i32,
    pub title: String,
    pub version_id: i64,
    pub price_minor: i64,
}

impl PgCheckout {
    /// Private, user-scoped offer metadata for native browser selection.
    /// Never returns bodies or editions from hidden/held books; maximum 101 rows.
    pub async fn selectable_batch_offers(
        &self,
        actor: i64,
        book_id: i64,
    ) -> Result<Vec<SelectableBatchOffer>, CheckoutError> {
        if actor <= 0 || book_id <= 0 {
            return Ok(Vec::new());
        }
        selectable_batch_offers_in(
            &self.pool,
            actor,
            book_id,
            self.creator_posting_enabled,
            None,
        )
        .await
    }
}

pub(super) async fn selectable_batch_offers_in<'e>(
    executor: impl sqlx::Executor<'e, Database = sqlx::Postgres>,
    actor: i64,
    book_id: i64,
    creator_posting_enabled: bool,
    selected: Option<&[i64]>,
) -> Result<Vec<SelectableBatchOffer>, CheckoutError> {
    let rows = sqlx::query(
        "SELECT c.id,c.chapter_no,c.title,c.price_amount,p.version_id
         FROM chapters c
         JOIN books b ON b.id=c.book_id
         JOIN users viewer ON viewer.id=$2 AND viewer.account_state='active'
         JOIN chapter_publications p ON p.chapter_id=c.id
         JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
         WHERE b.id=$1 AND tor_book_direct_current_eligible(b.id,b.visibility,b.lifecycle_status,b.lifecycle_revision,b.owner_user_id)
           AND b.visibility_status='active' AND NOT b.admin_hold AND NOT b.is_deleted
           AND (
               b.access_level='basic'
               OR (b.access_level='adult' AND viewer.adult_enabled)
               OR (b.access_level='pro_adult' AND EXISTS (
                   SELECT 1 FROM user_level_grants grant_state
                   WHERE grant_state.user_id=viewer.id
                     AND grant_state.level='pro_adult' AND grant_state.is_active
               ))
           )
           AND c.visibility='public' AND c.access_level='paid' AND c.price_amount>0
           AND NOT c.admin_hold AND NOT c.is_deleted
           AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
           AND (b.owner_user_id IS NULL OR b.owner_user_id<>$2)
           AND NOT tor_package_chapter_locked(b.package_only_layer_id, b.package_only_until, b.package_only_days, c.registered_at)
           AND NOT EXISTS (
               SELECT 1 FROM library_purchased_chapters owned
               WHERE owned.user_id=$2 AND owned.chapter_id=c.id
                 AND (
                     NOT $3::BOOLEAN
                     OR NOT EXISTS (
                       SELECT 1 FROM finance_direct_refund_postings refund
                       WHERE refund.purchase_id=owned.purchase_id
                     )
                 )
           )
           AND ($4::BIGINT[] IS NULL OR c.id=ANY($4))
         ORDER BY c.chapter_no,c.id LIMIT 101",
    )
    .bind(book_id)
    .bind(actor)
    .bind(creator_posting_enabled)
    .bind(selected.map(<[i64]>::to_vec))
    .fetch_all(executor)
    .await
    .map_err(|_| CheckoutError::Unavailable)?;
    rows.into_iter()
        .map(|row| {
            Ok(SelectableBatchOffer {
                chapter_id: row.try_get("id").map_err(|_| CheckoutError::Unavailable)?,
                chapter_no: row
                    .try_get("chapter_no")
                    .map_err(|_| CheckoutError::Unavailable)?,
                title: row
                    .try_get("title")
                    .map_err(|_| CheckoutError::Unavailable)?,
                version_id: row
                    .try_get("version_id")
                    .map_err(|_| CheckoutError::Unavailable)?,
                price_minor: row
                    .try_get("price_amount")
                    .map_err(|_| CheckoutError::Unavailable)?,
            })
        })
        .collect()
}

fn unavailable(error: sqlx::Error) -> BatchCheckoutError {
    if error
        .as_database_error()
        .and_then(|db| db.code())
        .as_deref()
        == Some("P0R38")
    {
        CheckoutError::InsufficientBalance.into()
    } else {
        CheckoutError::Unavailable.into()
    }
}

impl PgCheckout {
    /// Buy 2..20 unowned paid chapters of one book, or buy none.
    /// The input quote is sorted and SHA-256-bound to its user-scoped key.
    pub async fn checkout_batch_once(
        &self,
        command: &BatchPurchaseCommand,
    ) -> Result<BatchPurchaseReceipt, BatchCheckoutError> {
        let actor = command.actor().get();
        if command.wallet().get() != actor {
            return Err(BatchCheckoutError::InvalidBatch);
        }
        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        let count =
            i16::try_from(command.offers().len()).map_err(|_| BatchCheckoutError::InvalidBatch)?;

        let volume = command.volume_preview();
        let policy = volume.and_then(|preview| preview.quote.applied_policy);
        let scope = policy.map(|policy| match policy.scope() {
            VolumeDiscountScope::Account(_) => "account",
            VolumeDiscountScope::Book(_) => "book",
        });
        // Unique (actor,key) is the one global claim. Concurrent retries
        // wait for this transaction, never repeat the wallet debit.
        let claimed = sqlx::query_scalar::<_, i64>(
            "INSERT INTO chapter_batch_commands
               (user_id,command_key,request_sha256,item_count,
                volume_book_id,volume_owner_id,volume_book_revision,volume_account_revision,
                volume_policy_scope,volume_percent,volume_list_total_minor,volume_paid_total_minor)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)
             ON CONFLICT (user_id,command_key) DO NOTHING
             RETURNING user_id",
        )
        .bind(actor)
        .bind(command.key().as_str())
        .bind(command.request_sha256().as_slice())
        .bind(count)
        .bind(volume.map(|preview| preview.quote.book_id.get()))
        .bind(volume.and_then(|preview| preview.book_owner.map(UserId::get)))
        .bind(volume.map(|preview| preview.book_revision))
        .bind(volume.map(|preview| preview.account_revision))
        .bind(scope)
        .bind(policy.map(|policy| i16::from(policy.percent())))
        .bind(volume.map(|preview| preview.quote.list_total.get()))
        .bind(volume.map(|preview| preview.quote.total.get()))
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        let prior = sqlx::query(
            "SELECT request_sha256,item_count
             FROM chapter_batch_commands
             WHERE user_id=$1 AND command_key=$2 FOR UPDATE",
        )
        .bind(actor)
        .bind(command.key().as_str())
        .fetch_one(&mut *tx)
        .await
        .map_err(unavailable)?;
        let original_hash: Vec<u8> = prior.try_get("request_sha256").map_err(unavailable)?;
        let original_count: i16 = prior.try_get("item_count").map_err(unavailable)?;
        if original_hash.as_slice() != command.request_sha256() || original_count != count {
            return Err(CheckoutError::DuplicateKeyDifferentRequest.into());
        }

        if claimed.is_none() {
            // Never return the *current* wallet balance as a historic receipt.
            // Every paid line carries its own immutable journal snapshot.
            let rows = sqlx::query(
                "SELECT p.id,p.chapter_id,p.version_id,p.amount_minor,
                        e.balance_after_minor,i.volume_list_price_minor
                 FROM chapter_batch_items i
                 JOIN chapter_purchase_facts p
                   ON p.id=i.purchase_id AND p.user_id=i.user_id
                 JOIN reader_wallet_entries e
                   ON e.purchase_id=p.id AND e.user_id=p.user_id
                  AND e.kind='chapter_purchase'
                 WHERE i.user_id=$1 AND i.command_key=$2
                 ORDER BY i.position",
            )
            .bind(actor)
            .bind(command.key().as_str())
            .fetch_all(&mut *tx)
            .await
            .map_err(unavailable)?;
            if rows.len() != command.offers().len() {
                return Err(CheckoutError::Unavailable.into());
            }
            let mut purchases = Vec::with_capacity(rows.len());
            for (index, (offer, row)) in command.offers().iter().zip(&rows).enumerate() {
                let chapter: i64 = row.try_get("chapter_id").map_err(unavailable)?;
                let version: i64 = row.try_get("version_id").map_err(unavailable)?;
                let amount: i64 = row.try_get("amount_minor").map_err(unavailable)?;
                let list_price: Option<i64> = row
                    .try_get("volume_list_price_minor")
                    .map_err(unavailable)?;
                if chapter != offer.edition.chapter_id.get()
                    || version != offer.edition.version_id.get()
                    || amount != command.paid_price_at(index).get()
                    || list_price != volume.map(|_| offer.expected_price.get())
                {
                    return Err(CheckoutError::Unavailable.into());
                }
                let id: i64 = row.try_get("id").map_err(unavailable)?;
                let balance: i64 = row.try_get("balance_after_minor").map_err(unavailable)?;
                purchases.push(
                    receipt(id, chapter, version, amount, balance, true)
                        .map_err(BatchCheckoutError::from)?,
                );
            }
            let balance_after = purchases
                .last()
                .map(|item| item.balance_after)
                .ok_or(BatchCheckoutError::InvalidBatch)?;
            tx.commit().await.map_err(unavailable)?;
            return Ok(BatchPurchaseReceipt {
                purchases,
                total: command.total(),
                balance_after,
                replayed: true,
            });
        }

        if volume.is_some() && !self.batch_volume_discount_enabled {
            return Err(CheckoutError::StaleOffer.into());
        }

        // Match the author Book -> Chapter -> publication lock order.
        // Even a rejected mixed-book quote locks Books in ascending ID order;
        // the existing per-offer gates still decide eligibility and ownership.
        let chapter_ids: Vec<i64> = command
            .offers()
            .iter()
            .map(|offer| offer.edition.chapter_id.get())
            .collect();
        super::offer_locks::lock_books(&mut tx, &chapter_ids)
            .await
            .map_err(unavailable)?;

        // Lock all eligible offers BEFORE the wallet, just as D-02 does.
        // One Book only; this avoids lock inversions with another batch and
        // prevents an unrelated Book's terms being sold accidentally.
        let mut books_and_revisions = Vec::with_capacity(command.offers().len());
        let mut one_book = None;
        let mut first_age_tier: Option<String> = None;
        for (index, offer) in command.offers().iter().enumerate() {
            let row = sqlx::query(
                "SELECT p.version_id,c.price_amount,b.id AS book_id,
                        b.access_level AS book_age_tier,
                        st.current_revision AS share_revision
                 FROM chapters c
                 JOIN books b ON b.id=c.book_id
                 JOIN revenue_share_states st ON st.book_id=b.id
                 JOIN chapter_publications p ON p.chapter_id=c.id
                 JOIN chapter_versions v ON v.chapter_id=c.id AND v.id=p.version_id
                 WHERE c.id=$1 AND c.visibility='public' AND c.access_level='paid'
                   AND c.price_amount>0 AND NOT c.admin_hold AND NOT c.is_deleted
                   AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
                   AND tor_book_direct_current_eligible(b.id,b.visibility,b.lifecycle_status,b.lifecycle_revision,b.owner_user_id)
                   AND b.visibility_status='active' AND NOT b.admin_hold AND NOT b.is_deleted
                   AND b.access_level IS NOT NULL
                   AND (b.owner_user_id IS NULL OR b.owner_user_id<>$2)
                   AND NOT tor_package_chapter_locked(b.package_only_layer_id, b.package_only_until, b.package_only_days, c.registered_at)
                 FOR SHARE OF c,p,b",
            )
            .bind(offer.edition.chapter_id.get())
            .bind(actor)
            .fetch_optional(&mut *tx)
            .await
            .map_err(unavailable)?
            .ok_or(CheckoutError::Inaccessible)?;
            let version: i64 = row.try_get("version_id").map_err(unavailable)?;
            let price: i64 = row.try_get("price_amount").map_err(unavailable)?;
            if version != offer.edition.version_id.get() || price != offer.expected_price.get() {
                return Err(CheckoutError::StaleOffer.into());
            }
            let book: i64 = row.try_get("book_id").map_err(unavailable)?;
            let revision: i64 = row.try_get("share_revision").map_err(unavailable)?;
            if one_book.is_some_and(|first| first != book) {
                return Err(BatchCheckoutError::MixedBooks);
            }
            if one_book.is_none() {
                // All items share the same locked Book. Defer buyer/grant
                // locking until after the wallet so D-06/S038 uses the same
                // wallet -> user order during competing swaps.
                first_age_tier = Some(row.try_get("book_age_tier").map_err(unavailable)?);
            }
            one_book = Some(book);
            let sum: i64 = sqlx::query_scalar(
                "SELECT COALESCE(SUM(share_percent),0)::BIGINT
                 FROM revenue_share_assignments
                 WHERE book_id=$1 AND revision=$2",
            )
            .bind(book)
            .bind(revision)
            .fetch_one(&mut *tx)
            .await
            .map_err(unavailable)?;
            if sum != 100 {
                return Err(CheckoutError::Unavailable.into());
            }
            let terms = if self.creator_posting_enabled {
                Some(
                    super::revenue::load_terms(
                        &mut tx,
                        book,
                        revision,
                        command.paid_price_at(index).get(),
                    )
                    .await
                    .map_err(BatchCheckoutError::from)?,
                )
            } else {
                None
            };
            books_and_revisions.push((book, revision, terms));
        }

        if let Some(expected) = volume {
            if one_book != Some(expected.quote.book_id.get()) {
                return Err(CheckoutError::StaleOffer.into());
            }
            let actual = super::volume_quote::preview_under_lock(
                &mut tx,
                command.actor(),
                expected.quote.book_id,
                &chapter_ids,
                self.creator_posting_enabled,
                true,
            )
            .await?;
            if &actual != expected {
                return Err(CheckoutError::StaleOffer.into());
            }
        } else if self.batch_volume_discount_enabled
            && command.offers().len() >= crate::domain::batch_volume_discount::MIN_VOLUME_CHAPTERS
        {
            // Older callers must review the discounted terms instead of
            // silently paying list price for a now-discounted selection.
            let book = tor_contracts::paid_delivery::PositiveId::new(
                one_book.ok_or(BatchCheckoutError::InvalidBatch)?,
            )
            .map_err(|_| BatchCheckoutError::InvalidBatch)?;
            let current = super::volume_quote::preview_under_lock(
                &mut tx,
                command.actor(),
                book,
                &chapter_ids,
                self.creator_posting_enabled,
                true,
            )
            .await?;
            if current.quote.discount.get() > 0 {
                return Err(CheckoutError::StaleOffer.into());
            }
        }

        let balance = sqlx::query_scalar::<_, i64>(
            "SELECT balance_minor FROM reader_wallet_accounts
             WHERE user_id=$1 AND currency='RUB' FOR UPDATE",
        )
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?
        .unwrap_or(0);

        // The wallet lock must precede the A-owned buyer and pro-grant locks,
        // but all of them remain held until COMMIT or rollback. No debit can
        // occur after an age revocation that committed before this fence.
        let age_tier = first_age_tier.ok_or(BatchCheckoutError::InvalidBatch)?;
        super::age::require_purchase_tier(&mut tx, actor, &age_tier)
            .await
            .map_err(BatchCheckoutError::from)?;
        for offer in command.offers() {
            let already_owned = sqlx::query(
                "SELECT l.purchase_id,
                        EXISTS (
                            SELECT 1 FROM finance_direct_refund_postings refund
                            WHERE refund.purchase_id=l.purchase_id
                        ) AS settled_refund
                 FROM library_purchased_chapters l
                 WHERE l.user_id=$1 AND l.chapter_id=$2",
            )
            .bind(actor)
            .bind(offer.edition.chapter_id.get())
            .fetch_optional(&mut *tx)
            .await
            .map_err(unavailable)?;
            if let Some(row) = already_owned {
                let refunded: bool = row.try_get("settled_refund").map_err(unavailable)?;
                if !refunded {
                    return Err(CheckoutError::AlreadyOwned.into());
                }
                if !self.creator_posting_enabled {
                    return Err(CheckoutError::Unavailable.into());
                }
            }
        }
        if balance < command.total().get() {
            return Err(CheckoutError::InsufficientBalance.into());
        }

        let mut purchases: Vec<PurchaseReceipt> = Vec::with_capacity(command.offers().len());
        for (index, (offer, (book, revision, terms))) in
            command.offers().iter().zip(books_and_revisions).enumerate()
        {
            let price = command.paid_price_at(index).get();
            let after = sqlx::query_scalar::<_, i64>(
                "UPDATE reader_wallet_accounts
                 SET balance_minor=balance_minor-$2
                 WHERE user_id=$1 AND currency='RUB' AND balance_minor>=$2
                 RETURNING balance_minor",
            )
            .bind(actor)
            .bind(price)
            .fetch_optional(&mut *tx)
            .await
            .map_err(unavailable)?
            .ok_or(CheckoutError::InsufficientBalance)?;
            let position =
                i16::try_from(index + 1).map_err(|_| BatchCheckoutError::InvalidBatch)?;
            let journal_reference =
                format!("batch-wallet:{actor}:{}:{position}", command.key().as_str());
            let chapter = offer.edition.chapter_id.get();
            let version = offer.edition.version_id.get();
            let id = sqlx::query_scalar::<_, i64>(
                "INSERT INTO chapter_purchase_facts
                   (user_id,chapter_id,version_id,settlement_reference,amount_minor,
                    currency,first_grant_tracking_version,
                    refund_policy_version,refund_deadline_at)
                 VALUES($1,$2,$3,$4,$5,'RUB','c06-first-issue-v1',$6,
                        CASE WHEN $6::TEXT IS NULL THEN NULL
                            ELSE transaction_timestamp() +
                                 ($7::BIGINT * INTERVAL '1 second') END)
                 RETURNING id",
            )
            .bind(actor)
            .bind(chapter)
            .bind(version)
            .bind(&journal_reference)
            .bind(price)
            .bind(terms.as_ref().map(|t| t.refund_policy_version.as_str()))
            .bind(terms.as_ref().map(|t| t.refund_window_seconds))
            .fetch_one(&mut *tx)
            .await
            .map_err(|error| {
                if error
                    .as_database_error()
                    .and_then(|db| db.code())
                    .as_deref()
                    == Some("23505")
                {
                    BatchCheckoutError::Checkout(CheckoutError::AlreadyOwned)
                } else {
                    unavailable(error)
                }
            })?;
            sqlx::query(
                "INSERT INTO chapter_purchase_share_snapshots
                   (purchase_id,book_id,share_revision,gross_amount_minor)
                 VALUES($1,$2,$3,$4)",
            )
            .bind(id)
            .bind(book)
            .bind(revision)
            .bind(price)
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
            sqlx::query(
                "INSERT INTO chapter_purchase_share_lines
                   (purchase_id,user_id,share_percent)
                 SELECT $1,user_id,share_percent
                 FROM revenue_share_assignments
                 WHERE book_id=$2 AND revision=$3",
            )
            .bind(id)
            .bind(book)
            .bind(revision)
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
            sqlx::query(
                "INSERT INTO reader_wallet_entries
                   (user_id,kind,delta_minor,balance_after_minor,reference,purchase_id)
                 VALUES($1,'chapter_purchase',$2,$3,$4,$5)",
            )
            .bind(actor)
            .bind(-price)
            .bind(after)
            .bind(&journal_reference)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
            if let Some(terms) = &terms {
                super::revenue::post_purchase(&mut tx, id, book, revision, terms)
                    .await
                    .map_err(BatchCheckoutError::from)?;
            }
            sqlx::query(
                "INSERT INTO chapter_batch_items
                   (user_id,command_key,position,purchase_id,volume_list_price_minor)
                 VALUES($1,$2,$3,$4,$5)",
            )
            .bind(actor)
            .bind(command.key().as_str())
            .bind(position)
            .bind(id)
            .bind(volume.map(|_| offer.expected_price.get()))
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
            purchases.push(
                receipt(id, chapter, version, price, after, false)
                    .map_err(BatchCheckoutError::from)?,
            );
        }
        tx.commit().await.map_err(unavailable)?;
        let balance_after = purchases
            .last()
            .map(|item| item.balance_after)
            .ok_or(BatchCheckoutError::InvalidBatch)?;
        Ok(BatchPurchaseReceipt {
            purchases,
            total: command.total(),
            balance_after,
            replayed: false,
        })
    }
}
