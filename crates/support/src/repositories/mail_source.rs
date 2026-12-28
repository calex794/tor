//! Transactional capture of a new audited support reply and live eligibility.
use super::postgres::{unavailable, PgSupport};
use crate::domain::SupportError;
use sqlx::{Postgres, Transaction};
use tor_contracts::{
    auth::UserId,
    mail::{MailIntent, MailPurpose},
    paid_delivery::PositiveId,
};

/// Called only when the original audit insert succeeds, while the
/// conversation is locked. No backfill on idempotent reply replay.
/// Recheck the account proof later; do not lock an account from this
/// conversation-first transaction or copy its mailbox/private body.
pub(super) async fn capture_reply(
    tx: &mut Transaction<'_, Postgres>,
    event: i64,
    chat: i64,
    admin: i64,
) -> Result<(), SupportError> {
    sqlx::query(
        "INSERT INTO support_reply_mail_sources
             (event_id,recipient_user_id,mailbox_revision,created_at)
         SELECT m.id,u.id,u.mail_ownership_revision,m.created_at
         FROM support_messages m
         JOIN support_conversations c ON c.id=m.conversation_id
         JOIN admin_action_audit a ON a.resource_id=m.id AND a.actor_id=m.sender_user_id
          AND a.action='support.reply' AND a.resource_type='support_message'
          AND a.outcome='success'
         JOIN users u ON u.id=c.requester_user_id
         JOIN account_email_ownership p ON p.user_id=u.id
         WHERE m.id=$1 AND c.id=$2 AND m.sender_user_id=$3 AND m.sender_kind='admin'
           AND c.guest_identity_hash IS NULL AND c.expires_at IS NULL
           AND m.created_at=a.occurred_at
           AND u.account_state='active'
           AND p.verified_at IS NOT NULL AND p.verified_at<=m.created_at
           AND p.mailbox_revision=u.mail_ownership_revision
           AND p.address_sha256=sha256(convert_to(u.email_normalized,'UTF8'))
         ON CONFLICT(event_id) DO NOTHING",
    )
    .bind(event)
    .bind(chat)
    .bind(admin)
    .execute(&mut **tx)
    .await
    .map_err(unavailable)?;
    Ok(())
}

impl PgSupport {
    /// Resolve only a committed, still eligible original reply. This
    /// returns a revision, not the mailbox, message, or send authority.
    pub async fn mail_reply_revision(
        &self,
        intent: MailIntent,
    ) -> Result<Option<i64>, SupportError> {
        if intent.purpose != MailPurpose::SupportReply {
            return Ok(None);
        }
        sqlx::query_scalar(
            "SELECT mailbox_revision FROM support_reply_mail_ready
             WHERE event_id=$1 AND recipient_user_id=$2",
        )
        .bind(intent.event_id.get())
        .bind(intent.recipient.get())
        .fetch_optional(&self.pool)
        .await
        .map_err(unavailable)
    }

    pub async fn owns_mail_reply(&self, intent: MailIntent) -> Result<bool, SupportError> {
        Ok(self.mail_reply_revision(intent).await?.is_some())
    }

    /// The caller forwards these bounded references into the existing
    /// unique queue, and acknowledges only after a committed receipt.
    pub async fn pending_mail_replies(&self, limit: u32) -> Result<Vec<MailIntent>, SupportError> {
        let rows: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT event_id,recipient_user_id FROM support_reply_mail_ready
             WHERE forwarded_at IS NULL ORDER BY created_at,event_id LIMIT $1",
        )
        .bind(i64::from(limit.min(100)))
        .fetch_all(&self.pool)
        .await
        .map_err(unavailable)?;
        rows.into_iter()
            .map(|(event, user)| {
                Ok(MailIntent {
                    purpose: MailPurpose::SupportReply,
                    event_id: PositiveId::new(event).map_err(|_| SupportError::Unavailable)?,
                    recipient: UserId::new(user).map_err(|_| SupportError::Unavailable)?,
                })
            })
            .collect()
    }

    /// Acknowledgement is bookkeeping, never a new message or SMTP permit.
    pub async fn mark_mail_reply_enqueued(&self, intent: MailIntent) -> Result<bool, SupportError> {
        if intent.purpose != MailPurpose::SupportReply {
            return Ok(false);
        }
        let result = sqlx::query(
            "UPDATE support_reply_mail_sources SET forwarded_at=clock_timestamp()
             WHERE event_id=$1 AND recipient_user_id=$2 AND forwarded_at IS NULL",
        )
        .bind(intent.event_id.get())
        .bind(intent.recipient.get())
        .execute(&self.pool)
        .await
        .map_err(unavailable)?;
        Ok(result.rows_affected() == 1)
    }
}
