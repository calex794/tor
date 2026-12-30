//! Only a direct buyer may confirm the exact current encrypted publication.
use super::{DeliveryError, PgDirectEntitlements, PositiveId, ReadablePurchasesPage};
use crate::services::reader_views::EditionOffer;

impl PgDirectEntitlements {
    /// One bounded query for the current page. No version history is exposed.
    pub async fn edition_offers(
        &self,
        actor: PositiveId,
        page: &ReadablePurchasesPage,
    ) -> Result<Vec<EditionOffer>, DeliveryError> {
        if page.items.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<_> = page.items.iter().map(|item| item.purchase_id).collect();
        let offers = sqlx::query_as::<_, (i64, i64, i64, i32)>(
            "SELECT purchase_id,previous_version_id,version_id,version_no
             FROM tor_direct_edition_offers WHERE user_id=$1 AND purchase_id=ANY($2)",
        )
        .bind(actor.get())
        .bind(ids)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| DeliveryError::Unavailable)?;
        Ok(offers
            .into_iter()
            .map(
                |(purchase_id, previous_version_id, version_id, version_no)| EditionOffer {
                    purchase_id,
                    previous_version_id,
                    version_id,
                    version_no,
                },
            )
            .collect())
    }

    /// The form supplies compare-and-set conditions, never the source of a grant.
    /// The trigger checks the publication again after locking it. No first
    /// issuance, ledger operation, repurchase or Layer entitlement is created.
    pub async fn confirm_edition(
        &self,
        actor: PositiveId,
        session_digest: &[u8; 32],
        purchase: PositiveId,
        chapter: PositiveId,
        previous: PositiveId,
        offered: PositiveId,
    ) -> Result<(), DeliveryError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| DeliveryError::Unavailable)?;
        let locked = sqlx::query_scalar::<_, i64>(
            "SELECT id FROM chapter_purchase_facts
             WHERE user_id=$1 AND id=$2 AND chapter_id=$3 FOR UPDATE",
        )
        .bind(actor.get())
        .bind(purchase.get())
        .bind(chapter.get())
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| DeliveryError::Unavailable)?;
        if locked.is_none() {
            return Err(DeliveryError::Hidden);
        }
        let changed = sqlx::query(
            "INSERT INTO chapter_purchase_editions
                (purchase_id,user_id,chapter_id,original_version_id,version_id,previous_version_id)
             SELECT o.purchase_id,o.user_id,o.chapter_id,o.original_version_id,
                    o.version_id,o.previous_version_id
             FROM tor_direct_edition_offers o
             JOIN sessions s ON s.user_id=o.user_id AND s.token_hash=$6
             WHERE o.user_id=$1 AND o.purchase_id=$2 AND o.chapter_id=$3
               AND o.previous_version_id=$4 AND o.version_id=$5
               AND s.revoked_at IS NULL AND s.expires_at>clock_timestamp()
             FOR SHARE OF s",
        )
        .bind(actor.get())
        .bind(purchase.get())
        .bind(chapter.get())
        .bind(previous.get())
        .bind(offered.get())
        .bind(session_digest.as_slice())
        .execute(&mut *tx)
        .await
        .map_err(|error| {
            if error
                .as_database_error()
                .is_some_and(|db| db.is_check_violation() || db.is_unique_violation())
            {
                DeliveryError::Conflict
            } else {
                DeliveryError::Unavailable
            }
        })?;
        if changed.rows_affected() != 1 {
            return Err(DeliveryError::Conflict);
        }
        tx.commit().await.map_err(|_| DeliveryError::Unavailable)
    }
}
