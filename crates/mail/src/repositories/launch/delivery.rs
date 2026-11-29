//! Staged dispatch admission under the shared quota transaction.
//! The operator supplies a keyed secret from the accepted test mail, not the
//! public Message-ID. This is not a provider-signed inbox-delivery receipt.
use super::{load, lock_guard, operator_test::exact_recipient, PgMailLaunch};
use crate::{
    domain::{launch::LaunchSnapshot, quota::identity::QuotaKeySigner},
    repositories::postbox_profile::{operator, ProfileError},
};
use sqlx::{Postgres, Transaction};

/// Constructed from the server-owned sender configuration, never a request
/// recipient or signing key. The only browser input is the code.
#[derive(Clone, Copy)]
pub struct DispatchDelivery<'a> {
    code: &'a str,
    recipient: &'a str,
    signer: &'a QuotaKeySigner,
}

impl<'a> DispatchDelivery<'a> {
    pub fn new(code: &'a str, recipient: &'a str, signer: &'a QuotaKeySigner) -> Self {
        Self {
            code,
            recipient,
            signer,
        }
    }
}

impl PgMailLaunch {
    /// Advisory check before password verification or a provider probe.
    /// The activation transaction repeats the same predicate under its lock.
    pub async fn admin_check_dispatch_delivery(
        &self,
        digest: &[u8; 32],
        reviewed: &LaunchSnapshot,
        proof: DispatchDelivery<'_>,
    ) -> Result<(), ProfileError> {
        let mut tx = self.pool.begin().await?;
        let actor = operator(&mut tx, digest).await?;
        lock_guard(&mut tx).await?;
        let current = load(&mut tx).await?.ok_or(ProfileError::Conflict)?;
        if &current != reviewed
            || !current.ready_for_review()
            || !verified(&mut tx, actor, &current, proof).await?
        {
            return Err(ProfileError::Conflict);
        }
        tx.commit().await?;
        Ok(())
    }
}

/// Caller holds the live administrator and shared quota locks.
/// Only the latest activation may qualify: a later failed test or a prior
/// dispatch cannot reuse an earlier code. Missing/pruned history fails closed.
pub(super) async fn verified(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    current: &LaunchSnapshot,
    proof: DispatchDelivery<'_>,
) -> Result<bool, ProfileError> {
    if proof.code.len() != 64
        || !proof
            .code
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    {
        return Ok(false);
    }
    let recipient = exact_recipient(tx, actor, proof.recipient).await?;
    let keys = proof
        .signer
        .keys(&recipient, None)
        .map_err(|_| ProfileError::Invalid)?;
    let marker: Option<String> = sqlx::query_scalar(
        r#"WITH latest AS (
            SELECT * FROM mail_launch_activation_audit
            ORDER BY new_revision DESC LIMIT 1
        )
        SELECT f.marker FROM latest a
            JOIN mail_outbox m ON m.event_id=a.new_revision
              AND m.purpose='operator_test' AND m.recipient_user_id=a.actor_user_id
            JOIN mail_send_reservations r ON r.outbox_id=m.id AND r.generation=m.generation
            JOIN mail_feedback_attempts f ON f.outbox_id=m.id AND f.generation=m.generation
            JOIN mail_cost_month_reconciliation_audit c ON c.new_revision=$1
            CROSS JOIN mail_send_budget_guard g
            CROSS JOIN mail_postbox_profile p
            WHERE a.mode='operator_test' AND a.actor_user_id=$2 AND a.test_user_id=$2
              AND a.new_revision<c.new_revision AND c.actor_user_id=$2
              AND a.profile_digest=$3 AND a.month_start=$4::date
              AND a.postmaster_epoch=$5 AND a.database_oid=$6
              AND c.month_start=a.month_start AND c.evidence_sha256=$7
              AND c.evidence_sha256<>a.evidence_sha256
              AND c.new_reserved_attempts>a.reserved_attempts
              AND m.generation=1 AND m.status='accepted' AND m.finished_at IS NOT NULL
              AND r.purpose=m.purpose AND r.launch_intent_digest=a.intent_digest
              AND r.reserved_at>=a.created_at AND r.reserved_at<=m.finished_at
              AND m.finished_at<=c.created_at AND c.created_at<=clock_timestamp()
              AND f.recipient_key=r.recipient_key AND f.reserved_at=r.reserved_at
              AND g.singleton AND f.key_binding=g.key_binding
              AND p.singleton AND f.identity_id=p.identity_id
              AND r.recipient_key=$8 AND g.key_binding=$9
              AND NOT EXISTS (SELECT 1 FROM mail_recipient_suppression s
                  WHERE s.recipient_key=r.recipient_key
                    AND (s.suppressed_until IS NULL OR s.suppressed_until>clock_timestamp()))
        "#,
    )
    .bind(current.policy_revision())
    .bind(actor)
    .bind(current.profile_digest().as_slice())
    .bind(current.month())
    .bind(current.binding.postmaster_epoch)
    .bind(current.binding.database_oid)
    .bind(current.evidence().as_slice())
    .bind(keys.recipient().as_slice())
    .bind(keys.key_binding().as_slice())
    .fetch_optional(&mut **tx)
    .await?;
    Ok(marker.is_some_and(|marker| {
        proof
            .signer
            .verify_operator_delivery_code(&marker, proof.code)
    }))
}
