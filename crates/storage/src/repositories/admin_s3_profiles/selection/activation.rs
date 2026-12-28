//! Durable exact FREE authorization receipts. Runtime use remains stopped.
use super::{state, SelectionError};
use crate::domain::provider::valid_private_bucket;
use crate::repositories::admin_s3_profiles::{
    decode_candidate, master_key_from_env, step_up, AdminS3Error, PgAdminS3Profiles,
    PreparedS3Candidate, ENVELOPE_VERSION,
};
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Transaction};
use tor_contracts::auth::S3_FREE_ACTIVATION_STEP_UP_SCOPE;

#[cfg(feature = "s3")]
pub mod reconcile;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FreeActivationReceipt {
    pub activation_revision: i64,
    pub review_revision: i64,
    pub bucket: String,
    pub generation: [u8; 12],
    pub approval_id: i64,
}

#[derive(Clone, Copy)]
pub struct FreeActivationIntent<'a> {
    pub expected_activation_revision: i64,
    pub review_revision: i64,
    pub expected_bucket: &'a str,
    pub generation: [u8; 12],
    pub approval_id: i64,
    pub provider_sha256: [u8; 32],
    pub recovery_sha256: [u8; 32],
}

impl FreeActivationIntent<'_> {
    pub fn digest(&self) -> [u8; 32] {
        let mut digest = Sha256::new();
        digest.update(S3_FREE_ACTIVATION_STEP_UP_SCOPE.as_bytes());
        digest.update(self.expected_activation_revision.to_be_bytes());
        digest.update(self.review_revision.to_be_bytes());
        digest.update((self.expected_bucket.len() as u64).to_be_bytes());
        digest.update(self.expected_bucket.as_bytes());
        digest.update(self.generation);
        digest.update(self.approval_id.to_be_bytes());
        digest.update(self.provider_sha256);
        digest.update(self.recovery_sha256);
        digest.finalize().into()
    }

    fn valid(&self) -> bool {
        self.expected_activation_revision > 0
            && self.review_revision > 1
            && self.approval_id > 0
            && valid_private_bucket(self.expected_bucket)
            && self.provider_sha256 != [0; 32]
            && self.recovery_sha256 != [0; 32]
    }
}

type ReceiptRow = (i64, i64, String, Vec<u8>, i64);

async fn latest(
    tx: &mut Transaction<'_, Postgres>,
) -> Result<Option<FreeActivationReceipt>, SelectionError> {
    let row: Option<ReceiptRow> = sqlx::query_as(
        "SELECT activation_revision,review_revision,bucket,selected_nonce,approval_id
         FROM admin_s3_free_activations ORDER BY activation_revision DESC LIMIT 1",
    )
    .fetch_optional(&mut **tx)
    .await?;
    row.map(
        |(activation_revision, review_revision, bucket, generation, approval_id)| {
            Ok(FreeActivationReceipt {
                activation_revision,
                review_revision,
                bucket,
                generation: generation
                    .try_into()
                    .map_err(|_| AdminS3Error::Unavailable)?,
                approval_id,
            })
        },
    )
    .transpose()
}

impl PgAdminS3Profiles {
    /// Metadata only. An empty ledger is revision 1 with no authorization.
    pub async fn recorded_free_activation(
        &self,
    ) -> Result<Option<FreeActivationReceipt>, SelectionError> {
        let mut tx = self.pool.begin().await?;
        let receipt = latest(&mut tx).await?;
        tx.commit().await?;
        Ok(receipt)
    }

    /// Record the independently approved latest review using a distinct
    /// password proof. External reports must already have been verified by
    /// the operator; supplying two hashes alone cannot mint an approval.
    /// No network I/O, SDK publication, HTTP endpoint or runtime flag here.
    pub async fn record_free_activation(
        &self,
        digest: &[u8; 32],
        proof: &str,
        intent: &FreeActivationIntent<'_>,
    ) -> Result<FreeActivationReceipt, SelectionError> {
        if !intent.valid() {
            return Err(AdminS3Error::Invalid.into());
        }
        let key = master_key_from_env()?;
        let mut tx = self.pool.begin().await?;
        let actor = step_up::consume(
            &mut tx,
            digest,
            proof,
            S3_FREE_ACTIVATION_STEP_UP_SCOPE,
            intent.expected_activation_revision,
            &intent.digest(),
        )
        .await?;
        // Match save/review lock order; do not hold PG locks over provider I/O.
        let locked: Option<i16> =
            sqlx::query_scalar("SELECT id FROM admin_s3_profiles WHERE id=1 FOR UPDATE")
                .fetch_optional(&mut *tx)
                .await?;
        if locked.is_none() {
            return Err(SelectionError::Conflict);
        }
        let current = latest(&mut tx).await?;
        let revision = current
            .as_ref()
            .map_or(1, |receipt| receipt.activation_revision);
        if revision != intent.expected_activation_revision
            || current.as_ref().is_some_and(|receipt| {
                receipt.bucket != intent.expected_bucket
                    || receipt.review_revision >= intent.review_revision
            })
        {
            return Err(SelectionError::Conflict);
        }
        let reviewed = state(&mut tx).await?;
        if reviewed.revision != intent.review_revision
            || reviewed.bucket.as_deref() != Some(intent.expected_bucket)
            || reviewed.selected != Some(intent.generation)
        {
            return Err(SelectionError::Conflict);
        }
        let row: Option<(String, Vec<u8>, Vec<u8>)> = sqlx::query_as(
            "SELECT g.bucket,g.nonce,g.ciphertext
             FROM admin_s3_free_activation_approvals a
             JOIN admin_s3_profile_generations g
               ON g.bucket=a.bucket AND g.nonce=a.selected_nonce
             WHERE a.approval_id=$1 AND a.review_revision=$2 AND a.bucket=$3
               AND a.selected_nonce=$4 AND a.provider_sha256=$5
               AND a.recovery_sha256=$6 AND a.approved_at<=clock_timestamp()
               AND a.expires_at>clock_timestamp()",
        )
        .bind(intent.approval_id)
        .bind(intent.review_revision)
        .bind(intent.expected_bucket)
        .bind(intent.generation.as_slice())
        .bind(intent.provider_sha256.as_slice())
        .bind(intent.recovery_sha256.as_slice())
        .fetch_optional(&mut *tx)
        .await?;
        let (bucket, nonce, ciphertext) = row.ok_or(SelectionError::Conflict)?;
        decode_candidate(&key, bucket, &nonce, &ciphertext, ENVELOPE_VERSION)?;
        let next = revision.checked_add(1).ok_or(AdminS3Error::Unavailable)?;
        // Recheck the attestation lifetime at the actual append. The exact
        // immutable approval is consumed once by the UNIQUE approval_id.
        let recorded = sqlx::query(
            "INSERT INTO admin_s3_free_activations
               (activation_revision,previous_activation_revision,review_revision,
                bucket,selected_nonce,approval_id,actor_user_id,intent_digest)
             SELECT $1,$2,a.review_revision,a.bucket,a.selected_nonce,a.approval_id,$3,$4
             FROM admin_s3_free_activation_approvals a
             WHERE a.approval_id=$5 AND a.approved_at<=clock_timestamp()
               AND a.expires_at>clock_timestamp()",
        )
        .bind(next)
        .bind(current.as_ref().map(|receipt| receipt.activation_revision))
        .bind(actor)
        .bind(intent.digest().as_slice())
        .bind(intent.approval_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if recorded != 1 {
            return Err(SelectionError::Conflict);
        }
        tx.commit().await?;
        Ok(FreeActivationReceipt {
            activation_revision: next,
            review_revision: intent.review_revision,
            bucket: intent.expected_bucket.to_owned(),
            generation: intent.generation,
            approval_id: intent.approval_id,
        })
    }

    /// Recover only the exact latest durable authorization, never the latest
    /// candidate or stopped review. No historical arbitrary key lookup.
    /// Approval expiry limits recording, not the retained receipt. Recovery
    /// still requires separate startup/provider validation before live use.
    pub async fn prepare_recorded_free_generation(
        &self,
        expected_activation_revision: i64,
        expected_review_revision: i64,
        expected_bucket: &str,
        expected_generation: [u8; 12],
    ) -> Result<PreparedS3Candidate, SelectionError> {
        if expected_activation_revision < 2
            || expected_review_revision < 2
            || !valid_private_bucket(expected_bucket)
        {
            return Err(AdminS3Error::Invalid.into());
        }
        let key = master_key_from_env()?;
        let row: Option<(String, Vec<u8>, Vec<u8>)> = sqlx::query_as(
            "SELECT g.bucket,g.nonce,g.ciphertext
             FROM (SELECT activation_revision,review_revision,bucket,selected_nonce
                   FROM admin_s3_free_activations
                   ORDER BY activation_revision DESC LIMIT 1) a
             JOIN admin_s3_profile_generations g
               ON g.bucket=a.bucket AND g.nonce=a.selected_nonce
             WHERE a.activation_revision=$1 AND a.review_revision=$2
               AND a.bucket=$3 AND a.selected_nonce=$4",
        )
        .bind(expected_activation_revision)
        .bind(expected_review_revision)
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
}
