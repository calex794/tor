//! Reconcile a stopped local slot with the exact committed authorization.
//! No request/worker access, provider admission or live cutover authority.
use super::{latest, FreeActivationReceipt, PgAdminS3Profiles, SelectionError};
use crate::domain::provider::StorageError;
use crate::repositories::admin_s3_profiles::{
    selection::free_snapshot::{PreparedFreeS3Slot, PreparedFreeS3Snapshot},
    AdminS3Error,
};
use std::{sync::Arc, time::Duration};
use tokio::{sync::Mutex, time::timeout};

const REFRESH_TIMEOUT: Duration = Duration::from_secs(8);

pub type StoppedPreparedFreeS3 = (FreeActivationReceipt, Arc<PreparedFreeS3Snapshot>);

fn slot_error(error: StorageError) -> SelectionError {
    match error {
        StorageError::Conflict => SelectionError::Conflict,
        StorageError::Invalid => AdminS3Error::Invalid.into(),
        StorageError::Corrupt | StorageError::Unavailable => AdminS3Error::Unavailable.into(),
    }
}

/// Keep the stopped slot private: no caller can publish a merely reviewed
/// generation into this reconciler. The async mutex serializes refreshes of
/// its metadata; the short synchronous slot CAS never spans an await.
pub struct StoppedFreeS3Reconciler {
    bucket: String,
    slot: PreparedFreeS3Slot,
    receipt: Mutex<Option<FreeActivationReceipt>>,
}

impl StoppedFreeS3Reconciler {
    pub fn new(expected_bucket: &str) -> Result<Self, SelectionError> {
        Ok(Self {
            bucket: expected_bucket.to_owned(),
            slot: PreparedFreeS3Slot::new(expected_bucket).map_err(slot_error)?,
            receipt: Mutex::new(None),
        })
    }

    /// The caller reads the latest durable receipt and passes its complete
    /// identity (or None for an empty ledger). Only a successful refresh
    /// returns a prepared Arc. No stale fallback on errors. A later review
    /// alone cannot replace a recorded snapshot; an older ledger or receipt
    /// fails closed. This is a stopped preparation result, not a runtime lease.
    pub async fn reconcile(
        &self,
        profiles: &PgAdminS3Profiles,
        expected: Option<&FreeActivationReceipt>,
    ) -> Result<Option<StoppedPreparedFreeS3>, SelectionError> {
        timeout(REFRESH_TIMEOUT, self.reconcile_inner(profiles, expected))
            .await
            .map_err(|_| AdminS3Error::Unavailable)?
    }

    async fn reconcile_inner(
        &self,
        profiles: &PgAdminS3Profiles,
        expected: Option<&FreeActivationReceipt>,
    ) -> Result<Option<StoppedPreparedFreeS3>, SelectionError> {
        let mut current = self.receipt.lock().await;
        let observed = self.slot.acquire().map_err(slot_error)?;
        let prior = observed.as_deref().map(PreparedFreeS3Snapshot::identity);
        match (current.as_ref(), observed.as_ref()) {
            (None, None) => {}
            (Some(receipt), Some(snapshot))
                if receipt.bucket == snapshot.bucket()
                    && receipt.review_revision == snapshot.review_revision()
                    && receipt.generation == snapshot.generation() => {}
            _ => return Err(AdminS3Error::Unavailable.into()),
        }
        if expected.is_some_and(|receipt| receipt.bucket != self.bucket) {
            return Err(AdminS3Error::Invalid.into());
        }
        let unchanged = current.as_ref() == expected;
        if let Some(old) = current.as_ref() {
            if !unchanged
                && expected.is_none_or(|next| {
                    next.activation_revision <= old.activation_revision
                        || next.review_revision <= old.review_revision
                })
            {
                return Err(SelectionError::Conflict);
            }
        }

        // Expensive SDK construction takes place before the PostgreSQL
        // fence. A duplicate target reuses the already prepared Arc.
        let prepared = if unchanged {
            observed
        } else if let Some(next) = expected {
            Some(
                profiles
                    .prepare_recorded_free_snapshot(
                        next.activation_revision,
                        next.review_revision,
                        &self.bucket,
                        next.generation,
                    )
                    .await?,
            )
        } else {
            return Err(SelectionError::Conflict);
        };

        // Writers take FOR UPDATE on this same row. Read committed is
        // explicit so the following statement sees the committed receipt
        // after any competing writer releases its lock.
        let mut tx = profiles.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
            .execute(&mut *tx)
            .await?;
        // Bound server-side work as well as the caller's async deadline.
        // Dropping a future must not leave an indefinite blocked PG query.
        sqlx::query("SET LOCAL lock_timeout = '3s'")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL statement_timeout = '5s'")
            .execute(&mut *tx)
            .await?;
        let locked: Option<i16> =
            sqlx::query_scalar("SELECT id FROM admin_s3_profiles WHERE id=1 FOR SHARE")
                .fetch_optional(&mut *tx)
                .await?;
        if expected.is_some() && locked.is_none() {
            return Err(SelectionError::Conflict);
        }
        if latest(&mut tx).await?.as_ref() != expected {
            return Err(SelectionError::Conflict);
        }

        if !unchanged {
            let next = prepared.as_ref().ok_or(AdminS3Error::Unavailable)?;
            self.slot
                .replace_prepared(prior, Arc::clone(next))
                .map_err(slot_error)?;
            *current = expected.cloned();
        }
        // No network/provider I/O under the PG fence. The ledger is already
        // committed; this read-only transaction does not commit activation.
        // On cancellation or lost ACK the local prepared pair may exist, but
        // nothing is returned to the caller until a later refresh succeeds.
        tx.commit().await?;
        Ok(expected.cloned().zip(prepared))
    }
}
