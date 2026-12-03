//! Common terminal accounting for exact charged registration/support attempts.
use super::{bind_receipt, guard};
use crate::domain::{
    launch::CorrelatedCompletion,
    postbox::{marker_token, valid_id},
    MailOutcome,
};
use sqlx::{Postgres, Transaction};
use tor_contracts::mail::MailPurpose;

/// Caller owns commit/rollback and any purpose-specific account/proof lock.
/// Current eligibility and activation are not terminal accounting authority.
pub(super) async fn finish_correlated(
    tx: &mut Transaction<'_, Postgres>,
    completion: &CorrelatedCompletion,
    identity_id: &str,
    outcome: MailOutcome,
    provider_message_id: Option<&str>,
) -> Result<bool, sqlx::Error> {
    let claim = completion.claim;
    if !matches!(
        claim.intent.purpose,
        MailPurpose::RegistrationConfirmation | MailPurpose::SupportReply
    ) || !valid_id(identity_id)
        || (outcome != MailOutcome::Accepted && provider_message_id.is_some())
    {
        return Ok(false);
    }
    let Some(marker) = marker_token(&completion.marker) else {
        return Ok(false);
    };
    let Some(binding) = guard(tx).await? else {
        return Ok(false);
    };
    let updated = sqlx::query(
        "UPDATE mail_outbox m SET status=$9,lease_until=NULL,finished_at=clock_timestamp()
         FROM mail_feedback_attempts f,mail_send_reservations r
         WHERE m.id=$1 AND m.generation=$2 AND m.purpose=$10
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
    .bind(claim.intent.purpose.as_str())
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if updated != 1 {
        return Ok(false);
    }
    if let Some(message_id) = provider_message_id.filter(|id| valid_id(id)) {
        bind_receipt(tx, claim.id, claim.generation, identity_id, message_id).await?;
    }
    Ok(true)
}
