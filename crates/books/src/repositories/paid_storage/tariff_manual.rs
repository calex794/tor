//! DROP-U2c1: inactive B-owned manual tariff CAS and immutable receipt.
//! Trusted G caller must obtain fresh exact selected bytes before invoking
//! this kernel. No route, reader grant, scheduler or production caller.
use super::{
    map_write, tariff_candidate::inspect_tariff_candidate, tariff_illustrated::inspect_illustrated,
    IllustratedTariffCandidate, PgPaidStorage, TariffCandidate,
};
use crate::{
    repositories::guest_prefix::{
        store_tariff_guest_prefix, GuestPrefixTarget, PreparedGuestPrefix,
    },
    services::{
        authoring::{valid_command_key, AuthorError},
        paid_asset_markers::referenced_private_image_ids,
    },
};
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Transaction};

mod scheduled;
pub use scheduled::{
    ScheduledTariffCandidate, ScheduledTariffOpening, ScheduledTariffPlan, ScheduledTariffWork,
};

#[derive(Clone, Copy)]
pub struct ManualTariffChange<'a> {
    pub actor: i64,
    pub book: i64,
    pub expected: &'a TariffCandidate,
    pub new_price: i64,
    pub command_key: &'a str,
}

#[derive(Clone, Copy)]
struct TariffMutation<'a> {
    actor: i64,
    book: i64,
    expected: &'a TariffCandidate,
    new_price: i64,
}

impl<'a> From<ManualTariffChange<'a>> for TariffMutation<'a> {
    fn from(command: ManualTariffChange<'a>) -> Self {
        Self {
            actor: command.actor,
            book: command.book,
            expected: command.expected,
            new_price: command.new_price,
        }
    }
}

impl PgPaidStorage {
    /// A committed exact command can be acknowledged without another G read.
    /// The live owner/epoch fence still applies; no new write or reader grant.
    pub async fn replay_manual_tariff(
        &self,
        command: ManualTariffChange<'_>,
    ) -> Result<Option<i64>, AuthorError> {
        self.replay_tariff_mode(command, None).await
    }

    /// Exact illustrated command replay; the immutable image set must match.
    pub async fn replay_illustrated_manual_tariff(
        &self,
        command: ManualTariffChange<'_>,
        snapshot: &IllustratedTariffCandidate,
    ) -> Result<Option<i64>, AuthorError> {
        self.replay_tariff_mode(command, Some(snapshot)).await
    }

    async fn replay_tariff_mode(
        &self,
        command: ManualTariffChange<'_>,
        illustrated: Option<&IllustratedTariffCandidate>,
    ) -> Result<Option<i64>, AuthorError> {
        validate_mode(command, illustrated)?;
        let mut tx = self.pool.begin().await.map_err(map_write)?;
        lock_book(&mut tx, command.into()).await?;
        let prior = replay(&mut tx, command, receipt_assets(illustrated)).await?;
        tx.commit().await.map_err(map_write)?;
        Ok(prior)
    }

    /// Internal post-G transaction kernel, not an author-facing command.
    /// The digest check is defense in depth, not proof of provider I/O.
    /// Keep inactive until trusted G orchestration and D/guest parity pass.
    #[doc(hidden)]
    pub async fn commit_manual_tariff_after_verified_read(
        &self,
        command: ManualTariffChange<'_>,
        verified_markdown: &str,
    ) -> Result<i64, AuthorError> {
        self.commit_tariff_mode(command, verified_markdown, None)
            .await
    }

    /// Inactive internal kernel, only after trusted G verifies every image.
    /// The caller must not substitute request-provided text or asset evidence.
    #[doc(hidden)]
    pub async fn commit_illustrated_tariff_after_verified_read(
        &self,
        command: ManualTariffChange<'_>,
        snapshot: &IllustratedTariffCandidate,
        verified_markdown: &str,
    ) -> Result<i64, AuthorError> {
        self.commit_tariff_mode(command, verified_markdown, Some(snapshot))
            .await
    }

    async fn commit_tariff_mode(
        &self,
        command: ManualTariffChange<'_>,
        verified_markdown: &str,
        illustrated: Option<&IllustratedTariffCandidate>,
    ) -> Result<i64, AuthorError> {
        validate(command, verified_markdown, illustrated)?;
        // Reuse the verified body already obtained by G. No additional read,
        // queue generation or full-text storage is needed for an opening.
        let prefix = prepare_prefix(command.into(), verified_markdown)?;
        let mut tx = self.pool.begin().await.map_err(map_write)?;
        let result = apply(&mut tx, command, illustrated, prefix.as_ref()).await;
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

fn prepare_prefix(
    change: TariffMutation<'_>,
    markdown: &str,
) -> Result<Option<PreparedGuestPrefix>, AuthorError> {
    if change.new_price == 0 && change.expected.guest_policy_revision > 0 {
        Ok(Some(PreparedGuestPrefix::from_source(markdown)?))
    } else {
        Ok(None)
    }
}

fn validate_command(command: ManualTariffChange<'_>) -> Result<(), AuthorError> {
    if !valid_command_key(command.command_key) {
        return Err(AuthorError::Invalid);
    }
    validate_mutation(command.into())
}

fn validate_mutation(command: TariffMutation<'_>) -> Result<(), AuthorError> {
    let old = command.expected;
    if command.actor <= 0
        || command.book <= 0
        || old.ownership_revision <= 0
        || old.chapter_revision < 0
        || old.chapter_revision.checked_add(1).is_none()
        || old.price_amount < 0
        || command.new_price < 0
        || (old.price_amount == 0) == (command.new_price == 0)
    {
        return Err(AuthorError::Invalid);
    }
    Ok(())
}

fn receipt_assets(illustrated: Option<&IllustratedTariffCandidate>) -> &str {
    illustrated.map_or("[]", IllustratedTariffCandidate::receipt_assets)
}

fn validate_mode(
    command: ManualTariffChange<'_>,
    illustrated: Option<&IllustratedTariffCandidate>,
) -> Result<(), AuthorError> {
    validate_command(command)?;
    if let Some(snapshot) = illustrated
        && (snapshot.body != *command.expected || snapshot.assets().is_empty())
    {
        return Err(AuthorError::Conflict);
    }
    Ok(())
}

fn validate(
    command: ManualTariffChange<'_>,
    body: &str,
    illustrated: Option<&IllustratedTariffCandidate>,
) -> Result<(), AuthorError> {
    validate_mode(command, illustrated)?;
    validate_body(command.into(), body, illustrated)
}

fn validate_body(
    command: TariffMutation<'_>,
    body: &str,
    illustrated: Option<&IllustratedTariffCandidate>,
) -> Result<(), AuthorError> {
    let old = command.expected;
    let digest: [u8; 32] = Sha256::digest(body.as_bytes()).into();
    if body.is_empty()
        || body.len() > 200_000
        || body.chars().count() > 50_000
        || body.contains('\0')
        || body.contains('\r')
        || digest != old.plaintext_sha256
    {
        return Err(AuthorError::Conflict);
    }
    let referenced = referenced_private_image_ids(body).map_err(|_| AuthorError::Conflict)?;
    let mut attached = Vec::new();
    if let Some(snapshot) = illustrated {
        attached.extend(
            snapshot
                .assets()
                .iter()
                .map(|asset| asset.encrypted.object.object_id.as_str().to_owned()),
        );
        attached.sort_unstable();
    }
    if referenced != attached {
        return Err(AuthorError::Conflict);
    }
    Ok(())
}

async fn apply(
    tx: &mut Transaction<'_, Postgres>,
    command: ManualTariffChange<'_>,
    illustrated: Option<&IllustratedTariffCandidate>,
    prefix: Option<&PreparedGuestPrefix>,
) -> Result<i64, AuthorError> {
    let change = command.into();
    lock_book(tx, change).await?;
    if let Some(id) = replay(tx, command, receipt_assets(illustrated)).await? {
        return Ok(id);
    }
    apply_price(tx, change, illustrated).await?;
    let id = insert_receipt(tx, command, receipt_assets(illustrated)).await?;
    store_prefix(tx, change, prefix).await?;
    Ok(id)
}

async fn apply_price(
    tx: &mut Transaction<'_, Postgres>,
    command: TariffMutation<'_>,
    illustrated: Option<&IllustratedTariffCandidate>,
) -> Result<(), AuthorError> {
    lock_edition(tx, command).await?;
    let old = command.expected;
    recheck(tx, command, illustrated).await?;
    let affected = sqlx::query(
        "UPDATE chapters SET access_level=CASE WHEN $3::bigint=0 THEN 'free' ELSE 'paid' END,
            price_amount=$3,edit_revision=edit_revision+1
         WHERE id=$1 AND book_id=$2 AND edit_revision=$4 AND price_amount=$5",
    )
    .bind(old.pinned.chapter_id.get())
    .bind(command.book)
    .bind(command.new_price)
    .bind(old.chapter_revision)
    .bind(old.price_amount)
    .execute(&mut **tx)
    .await
    .map_err(map_write)?;
    if affected.rows_affected() != 1 {
        return Err(AuthorError::Conflict);
    }
    Ok(())
}

async fn store_prefix(
    tx: &mut Transaction<'_, Postgres>,
    command: TariffMutation<'_>,
    prefix: Option<&PreparedGuestPrefix>,
) -> Result<(), AuthorError> {
    let old = command.expected;
    if let Some(prefix) = prefix {
        store_tariff_guest_prefix(
            tx,
            GuestPrefixTarget {
                book_id: command.book,
                chapter_id: old.pinned.chapter_id.get(),
                version_id: old.pinned.version_id.get(),
                policy_revision: old.guest_policy_revision,
            },
            prefix,
        )
        .await?;
    }
    Ok(())
}

async fn recheck(
    tx: &mut Transaction<'_, Postgres>,
    command: TariffMutation<'_>,
    illustrated: Option<&IllustratedTariffCandidate>,
) -> Result<(), AuthorError> {
    let old = command.expected;
    if let Some(snapshot) = illustrated {
        // Released membership and attached object metadata are immutable.
        // Book/version/selector locks also fence all B publication writers.
        let live = inspect_illustrated(tx, command.actor, command.book, old.pinned)
            .await?
            .ok_or(AuthorError::Conflict)?;
        if live != *snapshot {
            return Err(AuthorError::Conflict);
        }
    } else {
        let live = inspect_tariff_candidate(&mut **tx, command.actor, command.book, old.pinned)
            .await?
            .ok_or(AuthorError::Conflict)?;
        if live != *old {
            return Err(AuthorError::Conflict);
        }
    }
    Ok(())
}

async fn lock_book(
    tx: &mut Transaction<'_, Postgres>,
    command: TariffMutation<'_>,
) -> Result<(), AuthorError> {
    // Same B Book fence used by checkout, authoring and owner transfer.
    let locked: Option<i64> = sqlx::query_scalar(
        "SELECT b.id FROM books b JOIN users u ON u.id=b.owner_user_id
         WHERE b.id=$1 AND b.owner_user_id=$2 AND u.account_state='active'
           AND b.visibility='public' AND b.visibility_status='active'
           AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
           AND NOT b.admin_hold AND NOT b.is_deleted FOR UPDATE OF b",
    )
    .bind(command.book)
    .bind(command.actor)
    .fetch_optional(&mut **tx)
    .await
    .map_err(map_write)?;
    if locked.is_none() {
        return Err(AuthorError::Conflict);
    }
    let epoch: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(id)+1,1) FROM book_owner_transfer_events WHERE book_id=$1",
    )
    .bind(command.book)
    .fetch_one(&mut **tx)
    .await
    .map_err(map_write)?;
    if epoch != command.expected.ownership_revision {
        return Err(AuthorError::Conflict);
    }
    Ok(())
}

async fn lock_edition(
    tx: &mut Transaction<'_, Postgres>,
    command: TariffMutation<'_>,
) -> Result<(), AuthorError> {
    let pinned = command.expected.pinned;
    // Lock the version as well as an existing selector. A first selector
    // insert must acquire the version FK's key-share lock; an existing
    // selector's generation cannot advance while this row is locked.
    let version: Option<i64> = sqlx::query_scalar(
        "SELECT v.id FROM chapters c
         JOIN chapter_publications p ON p.chapter_id=c.id
         JOIN chapter_versions v ON v.chapter_id=c.id AND v.id=p.version_id
         WHERE c.book_id=$1 AND c.id=$2 AND v.id=$3 FOR UPDATE OF c,p,v",
    )
    .bind(command.book)
    .bind(pinned.chapter_id.get())
    .bind(pinned.version_id.get())
    .fetch_optional(&mut **tx)
    .await
    .map_err(map_write)?;
    if version.is_none() {
        return Err(AuthorError::Conflict);
    }
    let _: Option<i64> = sqlx::query_scalar(
        "SELECT generation FROM encrypted_edition_placement_selection
         WHERE chapter_id=$1 AND version_id=$2 FOR UPDATE",
    )
    .bind(pinned.chapter_id.get())
    .bind(pinned.version_id.get())
    .fetch_optional(&mut **tx)
    .await
    .map_err(map_write)?;
    Ok(())
}

async fn replay(
    tx: &mut Transaction<'_, Postgres>,
    command: ManualTariffChange<'_>,
    assets: &str,
) -> Result<Option<i64>, AuthorError> {
    let old = command.expected;
    let prior: Option<(i64, bool)> = sqlx::query_as(
        "SELECT id, (book_id=$3 AND ownership_revision=$4 AND chapter_id=$5
            AND version_id=$6 AND object_id=$7::uuid AND expected_revision=$8
            AND old_price_amount=$9 AND new_price_amount=$10 AND plaintext_sha256=$11
            AND ciphertext_sha256=$12 AND ciphertext_bytes=$13 AND placement_generation=$14
            AND pack_id IS NOT DISTINCT FROM $15::uuid
            AND asset_snapshot=$16::text::jsonb)
         FROM chapter_tariff_transition_receipts WHERE owner_user_id=$1 AND command_key=$2",
    )
    .bind(command.actor)
    .bind(command.command_key)
    .bind(command.book)
    .bind(old.ownership_revision)
    .bind(old.pinned.chapter_id.get())
    .bind(old.pinned.version_id.get())
    .bind(old.object_id.as_str())
    .bind(old.chapter_revision)
    .bind(old.price_amount)
    .bind(command.new_price)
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

async fn insert_receipt(
    tx: &mut Transaction<'_, Postgres>,
    command: ManualTariffChange<'_>,
    assets: &str,
) -> Result<i64, AuthorError> {
    let old = command.expected;
    sqlx::query_scalar(
        "INSERT INTO chapter_tariff_transition_receipts
         (book_id,owner_user_id,ownership_revision,chapter_id,version_id,object_id,
          expected_revision,committed_revision,old_price_amount,new_price_amount,
          plaintext_sha256,ciphertext_sha256,ciphertext_bytes,placement_generation,pack_id,command_key,
          asset_snapshot)
         VALUES($1,$2,$3,$4,$5,$6::uuid,$7,$7+1,$8,$9,$10,$11,$12,$13,$14::uuid,$15,$16::text::jsonb)
         RETURNING id",
    )
    .bind(command.book)
    .bind(command.actor)
    .bind(old.ownership_revision)
    .bind(old.pinned.chapter_id.get())
    .bind(old.pinned.version_id.get())
    .bind(old.object_id.as_str())
    .bind(old.chapter_revision)
    .bind(old.price_amount)
    .bind(command.new_price)
    .bind(old.plaintext_sha256.as_slice())
    .bind(old.ciphertext_sha256.as_slice())
    .bind(old.ciphertext_bytes)
    .bind(old.placement_generation)
    .bind(old.pack_id.as_ref().map(|id| id.as_str()))
    .bind(command.command_key)
    .bind(assets)
    .fetch_one(&mut **tx)
    .await
    .map_err(map_write)
}
