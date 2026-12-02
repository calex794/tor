//! Terminal registration accounting, sharing the existing feedback guard.
use super::{correlated::finish_correlated, PgPostboxFeedback};
use crate::domain::{launch::RegistrationCompletion, postbox::valid_id, MailOutcome};
use tor_contracts::mail::MailPurpose;

impl PgPostboxFeedback {
    /// Finish the exact charged registration attempt, even if address
    /// invalidation or successful confirmation already removed the challenge.
    /// Definite nonacceptance revokes only its own unconsumed proof.
    /// Uncertain/accepted retains proof and charged quota, never retries.
    pub async fn finish_registration(
        &self,
        completion: &RegistrationCompletion,
        identity_id: &str,
        outcome: MailOutcome,
        provider_message_id: Option<&str>,
    ) -> Result<bool, sqlx::Error> {
        let claim = completion.correlation.claim;
        if claim.intent.purpose != MailPurpose::RegistrationConfirmation
            || claim.intent.event_id.get() != claim.intent.recipient.get()
            || !valid_id(identity_id)
            || (outcome != MailOutcome::Accepted && provider_message_id.is_some())
        {
            return Ok(false);
        }
        let mut tx = self.pool.begin().await?;
        let account: Option<i64> =
            sqlx::query_scalar("SELECT id FROM users WHERE id=$1 FOR UPDATE")
                .bind(claim.intent.recipient.get())
                .fetch_optional(&mut *tx)
                .await?;
        if account.is_none() {
            return Ok(false);
        }
        if !finish_correlated(
            &mut tx,
            &completion.correlation,
            identity_id,
            outcome,
            provider_message_id,
        )
        .await?
        {
            tx.rollback().await?;
            return Ok(false);
        }
        if matches!(outcome, MailOutcome::Failed | MailOutcome::Cancelled) {
            sqlx::query(
                "DELETE FROM account_email_ownership
                 WHERE user_id=$1 AND outbox_id=$2 AND generation=$3
                   AND mailbox_revision=$4 AND challenge_sha256=$5
                   AND verified_at IS NULL",
            )
            .bind(claim.intent.recipient.get())
            .bind(claim.id)
            .bind(claim.generation)
            .bind(completion.proof.mailbox_revision)
            .bind(completion.proof.digest.as_slice())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(true)
    }
}
