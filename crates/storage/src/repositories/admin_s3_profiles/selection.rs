//! Stopped exact-generation selection; no client or runtime activation.
use super::{decode_candidate, master_key_from_env, step_up, valid_bucket};
use super::{AdminS3Error, PgAdminS3Profiles, ENVELOPE_VERSION};
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Transaction};
use tor_contracts::auth::S3_GENERATION_SELECTION_STEP_UP_SCOPE;

pub mod activation;

#[cfg(feature = "s3")]
pub mod free_snapshot;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SelectionAction {
    Select,
    Rollback,
}

impl SelectionAction {
    const fn label(self) -> &'static str {
        match self {
            Self::Select => "select",
            Self::Rollback => "rollback",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SelectionError {
    Profile(AdminS3Error),
    Conflict,
}

impl From<AdminS3Error> for SelectionError {
    fn from(error: AdminS3Error) -> Self {
        Self::Profile(error)
    }
}

impl From<sqlx::Error> for SelectionError {
    fn from(_: sqlx::Error) -> Self {
        Self::Profile(AdminS3Error::Unavailable)
    }
}

/// Internal metadata only; never use this as a runtime activation receipt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectionState {
    pub revision: i64,
    pub bucket: Option<String>,
    pub selected: Option<[u8; 12]>,
    pub previous: Option<[u8; 12]>,
}

pub struct SelectionIntent<'a> {
    pub action: SelectionAction,
    pub expected_revision: i64,
    pub expected_bucket: &'a str,
    pub target: [u8; 12],
}

impl SelectionIntent<'_> {
    pub fn digest(&self) -> [u8; 32] {
        let mut digest = Sha256::new();
        digest.update(S3_GENERATION_SELECTION_STEP_UP_SCOPE.as_bytes());
        digest.update([match self.action {
            SelectionAction::Select => 1,
            SelectionAction::Rollback => 2,
        }]);
        digest.update(self.expected_revision.to_be_bytes());
        digest.update((self.expected_bucket.len() as u64).to_be_bytes());
        digest.update(self.expected_bucket.as_bytes());
        digest.update(self.target);
        digest.finalize().into()
    }
}

type SelectionRow = (i64, String, Vec<u8>, Option<Vec<u8>>);

async fn state(tx: &mut Transaction<'_, Postgres>) -> Result<SelectionState, SelectionError> {
    let row: Option<SelectionRow> = sqlx::query_as(
        "SELECT revision,bucket,selected_nonce,previous_nonce
         FROM admin_s3_generation_selections ORDER BY revision DESC LIMIT 1",
    )
    .fetch_optional(&mut **tx)
    .await?;
    let Some((revision, bucket, selected, previous)) = row else {
        return Ok(SelectionState {
            revision: 1,
            bucket: None,
            selected: None,
            previous: None,
        });
    };
    let selected = selected.try_into().map_err(|_| AdminS3Error::Unavailable)?;
    let previous = previous
        .map(|value| value.try_into().map_err(|_| AdminS3Error::Unavailable))
        .transpose()?;
    Ok(SelectionState {
        revision,
        bucket: Some(bucket),
        selected: Some(selected),
        previous,
    })
}

impl PgAdminS3Profiles {
    /// Backend-only stopped state; HTTP callers are deliberately absent.
    pub async fn selection_state(&self) -> Result<SelectionState, SelectionError> {
        let mut tx = self.pool.begin().await?;
        let current = state(&mut tx).await?;
        tx.commit().await?;
        Ok(current)
    }

    /// Prepare exactly the latest reviewed generation, not the latest save.
    /// The caller supplies an independent bucket and the reviewed revision
    /// and nonce. One statement observes a coherent committed selection.
    /// This is not authorization to activate: a later CAS must recheck the
    /// revision after preparation and validate independent provider evidence.
    pub async fn prepare_reviewed_generation(
        &self,
        expected_revision: i64,
        expected_bucket: &str,
        expected_generation: [u8; 12],
    ) -> Result<super::PreparedS3Candidate, SelectionError> {
        if expected_revision < 1 || !valid_bucket(expected_bucket) {
            return Err(AdminS3Error::Invalid.into());
        }
        let key = master_key_from_env()?;
        let row: Option<(String, Vec<u8>, Vec<u8>)> = sqlx::query_as(
            "SELECT g.bucket,g.nonce,g.ciphertext
             FROM (SELECT revision,bucket,selected_nonce
                   FROM admin_s3_generation_selections
                   ORDER BY revision DESC LIMIT 1) s
             JOIN admin_s3_profile_generations g
               ON g.bucket=s.bucket AND g.nonce=s.selected_nonce
             WHERE s.revision=$1 AND s.bucket=$2 AND s.selected_nonce=$3",
        )
        .bind(expected_revision)
        .bind(expected_bucket)
        .bind(expected_generation.as_slice())
        .fetch_optional(&self.pool)
        .await?;
        let (bucket, nonce, ciphertext) = row.ok_or(SelectionError::Conflict)?;
        Ok(decode_candidate(
            &key,
            bucket,
            &nonce,
            &ciphertext,
            ENVELOPE_VERSION,
        )?)
    }

    /// A successful review is an immutable decision, not a provider probe or
    /// active runtime configuration. Callers must supply the independently
    /// configured exact bucket and a fresh A-issued one-use proof.
    pub async fn review_generation(
        &self,
        digest: &[u8; 32],
        proof: &str,
        intent: &SelectionIntent<'_>,
    ) -> Result<SelectionState, SelectionError> {
        if intent.expected_revision < 1 || !valid_bucket(intent.expected_bucket) {
            return Err(AdminS3Error::Invalid.into());
        }
        let key = master_key_from_env()?;
        let mut tx = self.pool.begin().await?;
        let actor = step_up::consume(
            &mut tx,
            digest,
            proof,
            S3_GENERATION_SELECTION_STEP_UP_SCOPE,
            intent.expected_revision,
            &intent.digest(),
        )
        .await?;
        // Same lock order as save: live role/account, session, singleton.
        // Separate SELECT after waiting sees the latest committed review.
        let locked: Option<i16> =
            sqlx::query_scalar("SELECT id FROM admin_s3_profiles WHERE id=1 FOR UPDATE")
                .fetch_optional(&mut *tx)
                .await?;
        if locked.is_none() {
            return Err(SelectionError::Conflict);
        }
        let current = state(&mut tx).await?;
        if current.revision != intent.expected_revision
            || current
                .bucket
                .as_deref()
                .is_some_and(|bucket| bucket != intent.expected_bucket)
            || current.selected == Some(intent.target)
        {
            return Err(SelectionError::Conflict);
        }
        match intent.action {
            SelectionAction::Select => {
                let latest: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM admin_s3_profiles p
                     JOIN admin_s3_profile_generations g
                       ON p.nonce=g.nonce AND p.bucket=g.bucket
                      AND p.ciphertext=g.ciphertext AND p.verified_at=g.verified_at
                      AND p.updated_by_user_id=g.updated_by_user_id
                     WHERE p.id=1 AND p.encryption_version=2 AND NOT p.active
                       AND p.bucket=$1 AND p.nonce=$2)",
                )
                .bind(intent.expected_bucket)
                .bind(intent.target.as_slice())
                .fetch_one(&mut *tx)
                .await?;
                if !latest {
                    return Err(SelectionError::Conflict);
                }
            }
            SelectionAction::Rollback => {
                if current.previous != Some(intent.target) {
                    return Err(SelectionError::Conflict);
                }
            }
        }
        let row: Option<(String, Vec<u8>, Vec<u8>)> = sqlx::query_as(
            "SELECT bucket,nonce,ciphertext FROM admin_s3_profile_generations
             WHERE bucket=$1 AND nonce=$2",
        )
        .bind(intent.expected_bucket)
        .bind(intent.target.as_slice())
        .fetch_optional(&mut *tx)
        .await?;
        let (bucket, nonce, ciphertext) = row.ok_or(AdminS3Error::Unavailable)?;
        // Authenticate the stored envelope before recording a decision; no
        // reusable credentials leave this operation.
        decode_candidate(&key, bucket, &nonce, &ciphertext, ENVELOPE_VERSION)?;
        let revision = current
            .revision
            .checked_add(1)
            .ok_or(AdminS3Error::Unavailable)?;
        sqlx::query(
            "INSERT INTO admin_s3_generation_selections
               (revision,bucket,selected_nonce,previous_nonce,actor_user_id,action)
             VALUES($1,$2,$3,$4,$5,$6)",
        )
        .bind(revision)
        .bind(intent.expected_bucket)
        .bind(intent.target.as_slice())
        .bind(current.selected.as_ref().map(|value| value.as_slice()))
        .bind(actor)
        .bind(intent.action.label())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(SelectionState {
            revision,
            bucket: Some(intent.expected_bucket.to_owned()),
            selected: Some(intent.target),
            previous: current.selected,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generation_selection_labels_are_const_and_exact() {
        const LABELS: [&str; 2] = [
            SelectionAction::Select.label(),
            SelectionAction::Rollback.label(),
        ];
        assert_eq!(LABELS, ["select", "rollback"]);
    }
}
