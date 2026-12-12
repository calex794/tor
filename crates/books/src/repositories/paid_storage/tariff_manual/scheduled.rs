//! DROP-U2e1: exact scheduled text/illustrated opening, no chapter selection or timer.
//! A committed occurrence has its own receipt identity, never a manual key.
use super::*;
use crate::repositories::postgres::{PaidOpeningSlotClaim, PgAuthoring};

mod selection;
pub use selection::{ScheduledTariffCandidate, ScheduledTariffPlan, ScheduledTariffWork};

#[derive(Clone, Copy)]
pub struct ScheduledTariffOpening<'a> {
    pub owner: i64,
    pub claim: &'a PaidOpeningSlotClaim,
    pub expected: &'a TariffCandidate,
}

impl<'a> ScheduledTariffOpening<'a> {
    fn mutation(self) -> TariffMutation<'a> {
        TariffMutation {
            actor: self.owner,
            book: self.claim.book_id,
            expected: self.expected,
            new_price: 0,
        }
    }

    fn validate(self) -> Result<(), AuthorError> {
        validate_mutation(self.mutation())?;
        let claim = self.claim;
        if claim.policy_revision <= 0
            || claim.claim_epoch <= 0
            || !(0..=253_402_300_799).contains(&claim.target_unix)
            || claim.target_unix % 60 != 0
            || claim.verified_chapters < 0
            || claim.planned_chapters <= claim.verified_chapters
            || claim.max_work <= 0
        {
            return Err(AuthorError::Invalid);
        }
        Ok(())
    }
}

impl PgPaidStorage {
    /// Before provider I/O: authorize exact candidate, or return the original
    /// receipt for a matching command even when the occurrence is now closed.
    pub async fn preflight_scheduled_tariff(
        &self,
        opening: ScheduledTariffOpening<'_>,
    ) -> Result<Option<i64>, AuthorError> {
        self.preflight_scheduled_mode(opening, None).await
    }

    pub async fn preflight_scheduled_illustrated_tariff(
        &self,
        opening: ScheduledTariffOpening<'_>,
        snapshot: &IllustratedTariffCandidate,
    ) -> Result<Option<i64>, AuthorError> {
        self.preflight_scheduled_mode(opening, Some(snapshot)).await
    }

    async fn preflight_scheduled_mode(
        &self,
        opening: ScheduledTariffOpening<'_>,
        illustrated: Option<&IllustratedTariffCandidate>,
    ) -> Result<Option<i64>, AuthorError> {
        validate_snapshot(opening, illustrated)?;
        let change = opening.mutation();
        let mut tx = self.pool.begin().await.map_err(map_write)?;
        lock_book(&mut tx, change).await?;
        let prior = replay_scheduled(&mut tx, opening, receipt_assets(illustrated)).await?;
        if prior.is_none() {
            lock_bound_slot(&mut tx, opening.claim).await?;
            selection::require_next(&mut tx, opening).await?;
            lock_edition(&mut tx, change).await?;
            recheck(&mut tx, change, illustrated).await?;
        }
        tx.commit().await.map_err(map_write)?;
        Ok(prior)
    }

    /// Trusted G must verify selected bytes outside the transaction. A
    /// changed lease, authorization, edition, placement or guest policy
    /// rolls back the price, receipt, cap and slot together.
    #[doc(hidden)]
    pub async fn commit_scheduled_tariff_after_verified_read(
        &self,
        opening: ScheduledTariffOpening<'_>,
        markdown: &str,
    ) -> Result<i64, AuthorError> {
        self.commit_scheduled_mode(opening, markdown, None).await
    }

    /// The concrete G caller must verify all selected body and asset bytes.
    #[doc(hidden)]
    pub async fn commit_scheduled_illustrated_after_verified_read(
        &self,
        opening: ScheduledTariffOpening<'_>,
        snapshot: &IllustratedTariffCandidate,
        markdown: &str,
    ) -> Result<i64, AuthorError> {
        self.commit_scheduled_mode(opening, markdown, Some(snapshot))
            .await
    }

    async fn commit_scheduled_mode(
        &self,
        opening: ScheduledTariffOpening<'_>,
        markdown: &str,
        illustrated: Option<&IllustratedTariffCandidate>,
    ) -> Result<i64, AuthorError> {
        validate_snapshot(opening, illustrated)?;
        let change = opening.mutation();
        validate_body(change, markdown, illustrated)?;
        let prefix = prepare_prefix(change, markdown)?;
        let mut tx = self.pool.begin().await.map_err(map_write)?;
        let result = apply_scheduled(&mut tx, opening, illustrated, prefix.as_ref()).await;
        match result {
            Ok(id) => {
                tx.commit().await.map_err(map_write)?;
                Ok(id)
            }
            Err(error) => {
                tx.rollback().await.map_err(map_write)?;
                Err(error)
            }
        }
    }
}

fn validate_snapshot(
    opening: ScheduledTariffOpening<'_>,
    illustrated: Option<&IllustratedTariffCandidate>,
) -> Result<(), AuthorError> {
    opening.validate()?;
    if let Some(snapshot) = illustrated
        && (snapshot.body != *opening.expected || snapshot.assets().is_empty())
    {
        return Err(AuthorError::Conflict);
    }
    Ok(())
}

async fn apply_scheduled(
    tx: &mut Transaction<'_, Postgres>,
    opening: ScheduledTariffOpening<'_>,
    illustrated: Option<&IllustratedTariffCandidate>,
    prefix: Option<&PreparedGuestPrefix>,
) -> Result<i64, AuthorError> {
    let change = opening.mutation();
    lock_book(tx, change).await?;
    if let Some(id) = replay_scheduled(tx, opening, receipt_assets(illustrated)).await? {
        return Ok(id);
    }
    lock_bound_slot(tx, opening.claim).await?;
    selection::require_next(tx, opening).await?;
    apply_price(tx, change, illustrated).await?;
    let receipt = insert_scheduled(tx, opening, receipt_assets(illustrated)).await?;
    debit_slot(tx, opening.claim).await?;
    store_prefix(tx, change, prefix).await?;
    Ok(receipt)
}

async fn lock_bound_slot(
    tx: &mut Transaction<'_, Postgres>,
    claim: &PaidOpeningSlotClaim,
) -> Result<(), AuthorError> {
    PgAuthoring::require_live_paid_opening_authorization(tx, claim.book_id, claim.policy_revision)
        .await?;
    PgAuthoring::lock_paid_opening_slot_for_commit(tx, claim).await?;
    let cap: Option<i32> = sqlx::query_scalar(
        "SELECT remaining_openings FROM book_paid_opening_execution_caps
         WHERE book_id=$1 AND policy_revision=$2 AND authorization_id=$2
           AND enabled AND remaining_openings<>0 FOR UPDATE",
    )
    .bind(claim.book_id)
    .bind(claim.policy_revision)
    .fetch_optional(&mut **tx)
    .await
    .map_err(map_write)?;
    if cap.is_none() {
        return Err(AuthorError::Conflict);
    }
    let legacy: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM book_paid_opening_preparations
         WHERE book_id=$1 AND policy_revision=$2
           AND target_at=to_timestamp($3::bigint::double precision))",
    )
    .bind(claim.book_id)
    .bind(claim.policy_revision)
    .bind(claim.target_unix)
    .fetch_one(&mut **tx)
    .await
    .map_err(map_write)?;
    if legacy {
        return Err(AuthorError::Conflict);
    }
    Ok(())
}

async fn replay_scheduled(
    tx: &mut Transaction<'_, Postgres>,
    opening: ScheduledTariffOpening<'_>,
    assets: &str,
) -> Result<Option<i64>, AuthorError> {
    let old = opening.expected;
    let claim = opening.claim;
    let prior: Option<(i64, bool)> = sqlx::query_as(
        "SELECT id, (owner_user_id=$5 AND ownership_revision=$6 AND claim_epoch=$7
           AND version_id=$8 AND object_id=$9::uuid AND expected_revision=$10
           AND old_price_amount=$11 AND new_price_amount=0 AND plaintext_sha256=$12
           AND ciphertext_sha256=$13 AND ciphertext_bytes=$14 AND placement_generation=$15
           AND pack_id IS NOT DISTINCT FROM $16::uuid AND asset_snapshot=$17::text::jsonb)
         FROM chapter_tariff_transition_receipts
         WHERE book_id=$1 AND authorization_id=$2
           AND target_at=to_timestamp($3::bigint::double precision) AND chapter_id=$4",
    )
    .bind(claim.book_id)
    .bind(claim.policy_revision)
    .bind(claim.target_unix)
    .bind(old.pinned.chapter_id.get())
    .bind(opening.owner)
    .bind(old.ownership_revision)
    .bind(claim.claim_epoch)
    .bind(old.pinned.version_id.get())
    .bind(old.object_id.as_str())
    .bind(old.chapter_revision)
    .bind(old.price_amount)
    .bind(old.plaintext_sha256.as_slice())
    .bind(old.ciphertext_sha256.as_slice())
    .bind(old.ciphertext_bytes)
    .bind(old.placement_generation)
    .bind(old.pack_id.as_ref().map(|id| id.as_str()))
    .bind(assets)
    .fetch_optional(&mut **tx)
    .await
    .map_err(map_write)?;
    match prior {
        Some((id, true)) => Ok(Some(id)),
        Some((_, false)) => Err(AuthorError::Conflict),
        None => Ok(None),
    }
}

async fn insert_scheduled(
    tx: &mut Transaction<'_, Postgres>,
    opening: ScheduledTariffOpening<'_>,
    assets: &str,
) -> Result<i64, AuthorError> {
    let old = opening.expected;
    let claim = opening.claim;
    sqlx::query_scalar(
        "INSERT INTO chapter_tariff_transition_receipts
         (book_id,owner_user_id,ownership_revision,chapter_id,version_id,object_id,
          expected_revision,committed_revision,old_price_amount,new_price_amount,
          plaintext_sha256,ciphertext_sha256,ciphertext_bytes,placement_generation,pack_id,
          authorization_id,target_at,claim_epoch,asset_snapshot)
         VALUES($1,$2,$3,$4,$5,$6::uuid,$7,$7+1,$8,0,$9,$10,$11,$12,$13::uuid,
                $14,to_timestamp($15::bigint::double precision),$16,$17::text::jsonb)
         RETURNING id",
    )
    .bind(claim.book_id)
    .bind(opening.owner)
    .bind(old.ownership_revision)
    .bind(old.pinned.chapter_id.get())
    .bind(old.pinned.version_id.get())
    .bind(old.object_id.as_str())
    .bind(old.chapter_revision)
    .bind(old.price_amount)
    .bind(old.plaintext_sha256.as_slice())
    .bind(old.ciphertext_sha256.as_slice())
    .bind(old.ciphertext_bytes)
    .bind(old.placement_generation)
    .bind(old.pack_id.as_ref().map(|id| id.as_str()))
    .bind(claim.policy_revision)
    .bind(claim.target_unix)
    .bind(claim.claim_epoch)
    .bind(assets)
    .fetch_one(&mut **tx)
    .await
    .map_err(map_write)
}

async fn debit_slot(
    tx: &mut Transaction<'_, Postgres>,
    claim: &PaidOpeningSlotClaim,
) -> Result<(), AuthorError> {
    let cap = sqlx::query(
        "UPDATE book_paid_opening_execution_caps
         SET remaining_openings=CASE WHEN remaining_openings=-1 THEN -1 ELSE remaining_openings-1 END
         WHERE book_id=$1 AND policy_revision=$2 AND authorization_id=$2
           AND enabled AND remaining_openings<>0",
    )
    .bind(claim.book_id)
    .bind(claim.policy_revision)
    .execute(&mut **tx)
    .await
    .map_err(map_write)?;
    if cap.rows_affected() != 1 {
        return Err(AuthorError::Conflict);
    }
    PgAuthoring::lock_paid_opening_slot_for_commit(tx, claim).await?;
    let count = sqlx::query(
        "UPDATE book_paid_free_opening_slots s
         SET verified_chapters=s.verified_chapters+1,
             closed_at=CASE WHEN s.verified_chapters+1=s.planned_chapters OR cap.remaining_openings=0
                            THEN clock_timestamp() ELSE NULL END
         FROM book_paid_opening_execution_caps cap
         WHERE s.book_id=$1 AND s.policy_revision=$2
           AND s.target_at=to_timestamp($3::bigint::double precision)
           AND s.claim_epoch=$4 AND s.verified_chapters=$5 AND s.verified_chapters<s.planned_chapters
           AND s.closed_at IS NULL AND s.policy_invalidated_at IS NULL
           AND s.lease_expires_at>clock_timestamp()
           AND cap.book_id=s.book_id AND cap.policy_revision=s.policy_revision",
    )
    .bind(claim.book_id)
    .bind(claim.policy_revision)
    .bind(claim.target_unix)
    .bind(claim.claim_epoch)
    .bind(claim.verified_chapters)
    .execute(&mut **tx)
    .await
    .map_err(map_write)?;
    if count.rows_affected() != 1 {
        return Err(AuthorError::Conflict);
    }
    Ok(())
}
