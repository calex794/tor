//! Support-specific charged preparation and terminal accounting; no SMTP.
use super::{correlated::finish_correlated, PgPostboxFeedback, ProofPreparation};
use crate::domain::{
    launch::{DispatchGrant, PreparedDispatch, SupportCompletion},
    quota::{QuotaKeys, SupportBinding},
    MailOutcome,
};
use sqlx::{Postgres, Transaction};
use std::time::Instant;
use tor_contracts::mail::MailPurpose;

/// Shared original-event/current-mailbox admission. The eligibility view
/// rechecks the audit, account, proof, owner, revision and source age.
pub(in crate::repositories) async fn eligible(
    tx: &mut Transaction<'_, Postgres>,
    binding: &SupportBinding,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM support_reply_mail_ready s
         JOIN account_email_ownership p ON p.user_id=s.recipient_user_id
         WHERE s.event_id=$1 AND s.recipient_user_id=$2
           AND s.mailbox_revision=$3 AND p.address_sha256=$4)",
    )
    .bind(binding.intent.event_id.get())
    .bind(binding.intent.recipient.get())
    .bind(binding.mailbox_revision)
    .bind(binding.address_sha256.as_slice())
    .fetch_one(&mut **tx)
    .await
}

impl PgPostboxFeedback {
    /// Require the typed support source, exact charged recipient and common
    /// active dispatch grant. No challenge or private message is created.
    pub async fn prepare_support_reply_dispatch(
        &self,
        grant: &DispatchGrant,
        identity_id: &str,
        keys: QuotaKeys,
    ) -> Result<Option<PreparedDispatch>, sqlx::Error> {
        let Some(binding) = keys.support_binding(grant.claim().intent) else {
            return Ok(None);
        };
        let started = Instant::now();
        let marker = self
            .prepare_inner(
                grant.claim(),
                identity_id,
                ProofPreparation::Support(binding),
                Some((grant, keys)),
            )
            .await?;
        Ok(marker.map(|marker| PreparedDispatch::with_support(grant, marker, binding, started)))
    }

    /// Finalize the exact attempt even when eligibility, mailbox or process
    /// activation changed after preparation. Never refund or retry SMTP.
    pub async fn finish_support_reply(
        &self,
        completion: &SupportCompletion,
        identity_id: &str,
        outcome: MailOutcome,
        provider_message_id: Option<&str>,
    ) -> Result<bool, sqlx::Error> {
        if completion.correlation.claim.intent.purpose != MailPurpose::SupportReply {
            return Ok(false);
        }
        let mut tx = self.pool.begin().await?;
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
        tx.commit().await?;
        Ok(true)
    }
}
