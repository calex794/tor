//! Terminal registration accounting, sharing the existing feedback guard.
use super::{bind_receipt, guard, PgPostboxFeedback};
use crate::domain::{
    launch::RegistrationCompletion,
    postbox::{marker_token, valid_id},
    MailOutcome,
};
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
        let claim = completion.claim;
        if claim.intent.purpose != MailPurpose::RegistrationConfirmation
            || claim.intent.event_id.get() != claim.intent.recipient.get()
            || !valid_id(identity_id)
            || (outcome != MailOutcome::Accepted && provider_message_id.is_some())
        {
            return Ok(false);
        }
        let Some(marker) = marker_token(&completion.marker) else {
            return Ok(false);
        };
        let mut tx = self.pool.begin().await?;
        let account: Option<i64> =
            sqlx::query_scalar("SELECT id FROM users WHERE id=$1 FOR UPDATE")
                .bind(claim.intent.recipient.get())
                .fetch_optional(&mut *tx)
                .await?;
        if account.is_none() {
            return Ok(false);
        }
        let Some(binding) = guard(&mut tx).await? else {
            return Ok(false);
        };
        // Completion is independent of current activation: an operator stop,
        // mailbox change or proof consumption after SMTP must not discard
        // a known outcome. The exact precommitted marker and reservation
        // fence this transition, not the current contents of the mailbox.
        let updated = sqlx::query(
            "UPDATE mail_outbox m SET status=$9,lease_until=NULL,finished_at=clock_timestamp()
             FROM mail_feedback_attempts f,mail_send_reservations r
             WHERE m.id=$1 AND m.generation=$2 AND m.purpose='registration_confirmation'
               AND m.event_id=$3 AND m.recipient_user_id=$4 AND m.status='leased'
               AND m.lease_until>clock_timestamp()
               AND f.outbox_id=m.id AND f.generation=m.generation
               AND f.identity_id=$5 AND f.key_binding=$6 AND f.marker=$7
               AND r.outbox_id=m.id AND r.generation=m.generation
               AND r.purpose=m.purpose AND r.recipient_key=f.recipient_key
               AND r.reserved_at=f.reserved_at AND r.launch_intent_digest=$8",
        )
        .bind(claim.id)
        .bind(claim.generation)
        .bind(claim.intent.event_id.get())
        .bind(claim.intent.recipient.get())
        .bind(identity_id)
        .bind(&binding)
        .bind(marker)
        .bind(completion.activation_digest.as_slice())
        .bind(outcome.as_str())
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if updated != 1 {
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
        if let Some(message_id) = provider_message_id.filter(|id| valid_id(id)) {
            bind_receipt(&mut tx, claim.id, claim.generation, identity_id, message_id).await?;
        }
        tx.commit().await?;
        Ok(true)
    }
}
