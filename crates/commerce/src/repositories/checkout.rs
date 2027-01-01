//! D-02: buyer wallet, immutable purchase and ledger in one PostgreSQL commit.
//! No public funding route or payment provider. Only the owner can request a buy.
mod age;
mod batch;
mod offer_locks;
mod offers;
mod volume_quote;
pub use crate::domain::batch_volume_discount::VolumeCheckoutPreview;
pub use offers::PublishedChapterOffer;
pub(crate) mod revenue;
pub use batch::SelectableBatchOffer;

use crate::domain::money::{
    CheckoutError, CheckoutRepository, MoneyMinor, PurchaseCommand, PurchaseId, PurchaseReceipt,
};
use async_trait::async_trait;
use sqlx::{PgPool, Row};
use tor_contracts::paid_delivery::{ChapterVersionRef, PositiveId};

#[derive(Clone)]
pub struct PgCheckout {
    pool: PgPool,
    // Explicit staged activation, false for all currently exposed routes.
    creator_posting_enabled: bool,
    batch_volume_discount_enabled: bool,
}

fn unavailable(error: sqlx::Error) -> CheckoutError {
    if error
        .as_database_error()
        .and_then(|db| db.code())
        .as_deref()
        == Some("P0R38")
    {
        CheckoutError::InsufficientBalance
    } else {
        CheckoutError::Unavailable
    }
}

impl PgCheckout {
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            creator_posting_enabled: false,
            batch_volume_discount_enabled: false,
        }
    }

    /// Keep discounted debits off until the complete offer and receipt flow
    /// is ready. Test fixtures can opt in without exposing a public route.
    #[must_use]
    pub fn with_batch_volume_discount(mut self, enabled: bool) -> Self {
        self.batch_volume_discount_enabled = enabled;
        self
    }

    pub fn batch_volume_discount_enabled(&self) -> bool {
        self.batch_volume_discount_enabled
    }

    /// Only enable after operator-published, immutable revenue/refund terms.
    /// An absent policy fails closed before the buyer wallet is charged.
    #[must_use]
    pub fn with_creator_posting(mut self, enabled: bool) -> Self {
        self.creator_posting_enabled = enabled;
        self
    }
}

#[async_trait]
impl CheckoutRepository for PgCheckout {
    async fn checkout_once(
        &self,
        command: &PurchaseCommand,
    ) -> Result<PurchaseReceipt, CheckoutError> {
        let actor = command.actor_id.get();
        let chapter = command.edition.chapter_id.get();
        let version = command.edition.version_id.get();
        let price = command.expected_price.get();
        if actor <= 0
            || command.wallet_id.get() != actor
            || chapter <= 0
            || version <= 0
            || price <= 0
        {
            return Err(CheckoutError::Inaccessible);
        }

        let mut tx = self.pool.begin().await.map_err(unavailable)?;

        // B-owned publishing takes the Book lock before Chapter/version
        // locks. The command INSERT itself takes FK KEY SHARE locks on both
        // Chapter and expected version, so fencing after the claim is too late.
        // A separate statement also gives the offer read a post-wait snapshot.
        offer_locks::lock_books(&mut tx, &[chapter])
            .await
            .map_err(unavailable)?;

        // The unique (actor, key) claim serializes concurrent retries on every
        // replica. A failed checkout rolls the claim back with the wallet.
        let claimed = sqlx::query_scalar::<_, i64>(
            "INSERT INTO chapter_purchase_commands
              (user_id, command_key, chapter_id, expected_version_id, expected_price_minor)
             VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (user_id, command_key) DO NOTHING RETURNING user_id",
        )
        .bind(actor)
        .bind(command.idempotency_key.as_str())
        .bind(chapter)
        .bind(version)
        .bind(price)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;

        let prior = sqlx::query(
            "SELECT chapter_id, expected_version_id, expected_price_minor, purchase_id
             FROM chapter_purchase_commands
             WHERE user_id=$1 AND command_key=$2 FOR UPDATE",
        )
        .bind(actor)
        .bind(command.idempotency_key.as_str())
        .fetch_one(&mut *tx)
        .await
        .map_err(unavailable)?;
        if prior.try_get::<i64, _>("chapter_id").map_err(unavailable)? != chapter
            || prior
                .try_get::<i64, _>("expected_version_id")
                .map_err(unavailable)?
                != version
            || prior
                .try_get::<i64, _>("expected_price_minor")
                .map_err(unavailable)?
                != price
        {
            return Err(CheckoutError::DuplicateKeyDifferentRequest);
        }

        if claimed.is_none() {
            let id = prior
                .try_get::<Option<i64>, _>("purchase_id")
                .map_err(unavailable)?
                .ok_or(CheckoutError::Unavailable)?;
            // The original balance snapshot is stored in the immutable ledger.
            // Do not return today's wallet balance as a historical receipt.
            let row = sqlx::query(
                "SELECT p.chapter_id, p.version_id, p.amount_minor,
                        e.balance_after_minor
                 FROM chapter_purchase_facts p
                 JOIN reader_wallet_entries e
                   ON e.purchase_id=p.id AND e.user_id=p.user_id
                 WHERE p.id=$1 AND p.user_id=$2 AND e.kind='chapter_purchase'",
            )
            .bind(id)
            .bind(actor)
            .fetch_one(&mut *tx)
            .await
            .map_err(unavailable)?;
            let receipt = receipt(
                id,
                row.try_get("chapter_id").map_err(unavailable)?,
                row.try_get("version_id").map_err(unavailable)?,
                row.try_get("amount_minor").map_err(unavailable)?,
                row.try_get("balance_after_minor").map_err(unavailable)?,
                true,
            )?;
            tx.commit().await.map_err(unavailable)?;
            return Ok(receipt);
        }

        // Hold share locks on the exact published version, current price and
        // moderation state while the money transaction is in progress.
        let offer = sqlx::query(
            "SELECT p.version_id, c.price_amount, b.id AS book_id,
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
             FOR SHARE OF c, p, b",
        )
        .bind(chapter)
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?
        .ok_or(CheckoutError::Inaccessible)?;
        if offer.try_get::<i64, _>("version_id").map_err(unavailable)? != version
            || offer
                .try_get::<i64, _>("price_amount")
                .map_err(unavailable)?
                != price
        {
            return Err(CheckoutError::StaleOffer);
        }

        // Keep the Book age tier from the locked offer. The A-owned user/grant
        // rows are locked AFTER the wallet to preserve D-06/S038 lock order:
        // wallet UPDATE -> users SHARE -> active pro grant SHARE -> debit.
        // A successful historic idempotency replay has already returned above.
        let age_tier: String = offer.try_get("book_age_tier").map_err(unavailable)?;

        // B-10 economics is authoritative ONLY through immutable revisions.
        // The FOR SHARE Book lock above fences B-owned schedule CAS until
        // purchase, snapshot and buyer debit commit atomically.
        let economic_book_id: i64 = offer.try_get("book_id").map_err(unavailable)?;
        let share_revision: i64 = offer.try_get("share_revision").map_err(unavailable)?;
        let share_total: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(share_percent),0)::BIGINT
             FROM revenue_share_assignments
             WHERE book_id=$1 AND revision=$2",
        )
        .bind(economic_book_id)
        .bind(share_revision)
        .fetch_one(&mut *tx)
        .await
        .map_err(unavailable)?;
        if share_total != 100 {
            return Err(CheckoutError::Unavailable);
        }
        let finance_terms = if self.creator_posting_enabled {
            Some(revenue::load_terms(&mut tx, economic_book_id, share_revision, price).await?)
        } else {
            None
        };

        // Lock the wallet across DISTINCT purchase keys to prohibit overspend.
        let balance = sqlx::query_scalar::<_, i64>(
            "SELECT balance_minor FROM reader_wallet_accounts
             WHERE user_id=$1 AND currency='RUB' FOR UPDATE",
        )
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;

        // Existing swaps lock the wallet before the S038 reservation trigger
        // locks users. Taking users first caused a PostgreSQL deadlock against
        // D-06's swap-vs-checkout race. Keep the age fence through COMMIT.
        age::require_purchase_tier(&mut tx, actor, &age_tier).await?;

        let owned = sqlx::query(
            "SELECT l.purchase_id,
                    EXISTS (
                      SELECT 1 FROM finance_direct_refund_postings refund
                      WHERE refund.purchase_id=l.purchase_id
                    ) AS settled_refund
             FROM library_purchased_chapters l
             WHERE l.user_id=$1 AND l.chapter_id=$2",
        )
        .bind(actor)
        .bind(chapter)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        if let Some(row) = owned {
            let refunded: bool = row.try_get("settled_refund").map_err(unavailable)?;
            if !refunded {
                return Err(CheckoutError::AlreadyOwned);
            }
            // A refunded purchase may be reacquired only with a new exact
            // D-08 creator/platform posting. Never a wallet-only repeat sale.
            if !self.creator_posting_enabled {
                return Err(CheckoutError::Unavailable);
            }
        }
        let balance = balance.unwrap_or(0);
        if balance < price {
            return Err(CheckoutError::InsufficientBalance);
        }

        // The conditional debit is defensive even though the wallet is locked.
        let after = sqlx::query_scalar::<_, i64>(
            "UPDATE reader_wallet_accounts SET balance_minor=balance_minor-$2
             WHERE user_id=$1 AND currency='RUB' AND balance_minor >= $2
             RETURNING balance_minor",
        )
        .bind(actor)
        .bind(price)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?
        .ok_or(CheckoutError::InsufficientBalance)?;

        let settlement = format!("wallet:{actor}:{}", command.idempotency_key.as_str());
        // The installed DB trigger creates the pinned LibraryItem and protects
        // it from mutation. A failure there also rolls the wallet debit back.
        let purchase_id = sqlx::query_scalar::<_, i64>(
            "INSERT INTO chapter_purchase_facts
              (user_id, chapter_id, version_id, settlement_reference, amount_minor,
               currency, first_grant_tracking_version, refund_policy_version,
               refund_deadline_at)
             VALUES ($1, $2, $3, $4, $5, 'RUB', 'c06-first-issue-v1',
                     $6, CASE WHEN $6::TEXT IS NULL THEN NULL
                         ELSE transaction_timestamp() +
                              ($7::BIGINT * INTERVAL '1 second') END)
             RETURNING id",
        )
        .bind(actor)
        .bind(chapter)
        .bind(version)
        .bind(&settlement)
        .bind(price)
        .bind(
            finance_terms
                .as_ref()
                .map(|t| t.refund_policy_version.as_str()),
        )
        .bind(finance_terms.as_ref().map(|t| t.refund_window_seconds))
        .fetch_one(&mut *tx)
        .await
        .map_err(|error| {
            if error
                .as_database_error()
                .and_then(|db| db.code())
                .as_deref()
                == Some("23505")
            {
                CheckoutError::AlreadyOwned
            } else {
                CheckoutError::Unavailable
            }
        })?;

        // Provenance and exact beneficiary percentages are frozen alongside
        // the purchase. These rows are NOT payouts or platform-fee accounting;
        // D's fee, rounding, hold and earnings ledger remains a separate gate.
        sqlx::query(
            "INSERT INTO chapter_purchase_share_snapshots
             (purchase_id,book_id,share_revision,gross_amount_minor)
             VALUES($1,$2,$3,$4)",
        )
        .bind(purchase_id)
        .bind(economic_book_id)
        .bind(share_revision)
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
        .bind(purchase_id)
        .bind(economic_book_id)
        .bind(share_revision)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;

        sqlx::query(
            "INSERT INTO reader_wallet_entries
              (user_id, kind, delta_minor, balance_after_minor, reference, purchase_id)
             VALUES ($1, 'chapter_purchase', $2, $3, $4, $5)",
        )
        .bind(actor)
        .bind(-price)
        .bind(after)
        .bind(&settlement)
        .bind(purchase_id)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;

        if let Some(terms) = &finance_terms {
            revenue::post_purchase(
                &mut tx,
                purchase_id,
                economic_book_id,
                share_revision,
                terms,
            )
            .await?;
        }

        sqlx::query(
            "UPDATE chapter_purchase_commands SET purchase_id=$3
             WHERE user_id=$1 AND command_key=$2",
        )
        .bind(actor)
        .bind(command.idempotency_key.as_str())
        .bind(purchase_id)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;

        tx.commit().await.map_err(unavailable)?;
        receipt(purchase_id, chapter, version, price, after, false)
    }
}

fn receipt(
    purchase_id: i64,
    chapter_id: i64,
    version_id: i64,
    amount: i64,
    balance_after: i64,
    replayed: bool,
) -> Result<PurchaseReceipt, CheckoutError> {
    Ok(PurchaseReceipt {
        purchase_id: PurchaseId::new(purchase_id).map_err(|_| CheckoutError::Unavailable)?,
        pinned: ChapterVersionRef {
            chapter_id: PositiveId::new(chapter_id).map_err(|_| CheckoutError::Unavailable)?,
            version_id: PositiveId::new(version_id).map_err(|_| CheckoutError::Unavailable)?,
        },
        amount: MoneyMinor::new(amount).map_err(|_| CheckoutError::Unavailable)?,
        balance_after: MoneyMinor::new(balance_after).map_err(|_| CheckoutError::Unavailable)?,
        replayed,
    })
}
