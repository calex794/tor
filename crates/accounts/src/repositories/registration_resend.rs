//! Explicit account-owned resend reference. No HTTP or direct queue writes.
use super::{email_ownership::MailboxCandidate, registration_mail::digest, PgAccounts};
use tor_contracts::{
    auth::UserId,
    mail::{MailIntent, MailPurpose, RegistrationMailEvidence, SignupMailSource},
    paid_delivery::PositiveId,
};

fn invalid() -> sqlx::Error {
    sqlx::Error::Protocol("invalid registration resend reference".to_owned())
}

fn intent(user: i64, event: i64) -> Result<MailIntent, sqlx::Error> {
    if user == event {
        return Err(invalid());
    }
    Ok(MailIntent {
        purpose: MailPurpose::RegistrationConfirmation,
        event_id: PositiveId::new(event).map_err(|_| invalid())?,
        recipient: UserId::new(user).map_err(|_| invalid())?,
    })
}

fn resend(request: MailIntent) -> bool {
    request.purpose == MailPurpose::RegistrationConfirmation
        && request.event_id.get() != request.recipient.get()
}

type SourceRow = (String, i64, Vec<u8>, Option<Vec<u8>>, Vec<u8>);

/// Private account-page state. A saved address is not proof of ownership.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RegistrationEmailState {
    Verified,
    CodeActive,
    Waiting,
    Ready,
}

impl PgAccounts {
    pub async fn registration_email_state(
        &self,
        actor: UserId,
    ) -> Result<Option<RegistrationEmailState>, sqlx::Error> {
        let row: Option<String> = sqlx::query_scalar(
            "SELECT CASE
                 WHEN p.verified_at IS NOT NULL THEN 'verified'
                 WHEN p.expires_at>clock_timestamp() THEN 'code_active'
                 WHEN r.created_at>clock_timestamp()-interval '120 seconds' THEN 'waiting'
                 ELSE 'ready' END
             FROM users u
             LEFT JOIN account_email_ownership p ON p.user_id=u.id
               AND p.mailbox_revision=u.mail_ownership_revision
               AND p.address_sha256=sha256(convert_to(u.email_normalized,'UTF8'))
             LEFT JOIN account_registration_resend_requests r ON r.user_id=u.id
               AND r.mailbox_revision=u.mail_ownership_revision
               AND r.address_sha256=sha256(convert_to(u.email_normalized,'UTF8'))
             WHERE u.id=$1 AND u.account_state='active'",
        )
        .bind(actor.get())
        .fetch_optional(self.pool())
        .await?;
        row.map(|state| match state.as_str() {
            "verified" => Ok(RegistrationEmailState::Verified),
            "code_active" => Ok(RegistrationEmailState::CodeActive),
            "waiting" => Ok(RegistrationEmailState::Waiting),
            "ready" => Ok(RegistrationEmailState::Ready),
            _ => Err(invalid()),
        })
        .transpose()
    }

    /// Trusted ingress: the candidate and quota evidence must come from the
    /// current account, signer and verified peer, never browser fields.
    /// Recheck the exact mailbox and live session under the account lock.
    /// A request does not invalidate the current proof or send anything.
    pub async fn request_registration_resend(
        &self,
        actor: UserId,
        session_sha256: &[u8; 32],
        expected: &MailboxCandidate,
        source: SignupMailSource,
    ) -> Result<Option<MailIntent>, sqlx::Error> {
        let mut tx = self.pool().begin().await?;
        let current: Option<(String, i64)> = sqlx::query_as(
            "SELECT email_normalized,mail_ownership_revision FROM users
             WHERE id=$1 AND account_state='active' FOR UPDATE",
        )
        .bind(actor.get())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(current) = current.and_then(|(address, revision)| {
            MailboxCandidate::from_account(actor, &address, revision)
        }) else {
            return Ok(None);
        };
        if !current.same_mailbox(expected) {
            return Ok(None);
        }
        let live: Option<i64> = sqlx::query_scalar(
            "SELECT user_id FROM sessions WHERE user_id=$1 AND token_hash=$2
             AND revoked_at IS NULL AND expires_at>clock_timestamp() FOR UPDATE",
        )
        .bind(actor.get())
        .bind(session_sha256.as_slice())
        .fetch_optional(&mut *tx)
        .await?;
        if live.is_none() {
            return Ok(None);
        }
        // One short-lived request per account. A replacement has a new
        // event ID, even when the previous queue acknowledgement was lost.
        // Consume an extra sequence value if it equals this account's ID.
        let event: Option<i64> = sqlx::query_scalar(
            "WITH next_id AS MATERIALIZED
                (SELECT nextval('account_registration_resend_event_seq') AS id)
             INSERT INTO account_registration_resend_requests AS r
                 (id,user_id,mailbox_revision,address_sha256,recipient_key,
                  registration_ip_key,key_binding,created_at)
             SELECT CASE WHEN next_id.id=$1
                         THEN nextval('account_registration_resend_event_seq')
                         ELSE next_id.id END,
                    $1,$3,$4,$5,$6,$7,clock_timestamp()
             FROM next_id
             WHERE EXISTS (
                 SELECT 1 FROM sessions WHERE user_id=$1 AND token_hash=$2
                 AND revoked_at IS NULL AND expires_at>clock_timestamp()
             ) AND NOT EXISTS (
                 SELECT 1 FROM account_email_ownership
                 WHERE user_id=$1
                   AND (verified_at IS NOT NULL OR expires_at>clock_timestamp())
             )
             ON CONFLICT(user_id) DO UPDATE SET
                 id=EXCLUDED.id,mailbox_revision=EXCLUDED.mailbox_revision,
                 address_sha256=EXCLUDED.address_sha256,recipient_key=EXCLUDED.recipient_key,
                 registration_ip_key=EXCLUDED.registration_ip_key,key_binding=EXCLUDED.key_binding,
                 created_at=EXCLUDED.created_at,forwarded_at=NULL
             WHERE r.created_at<=clock_timestamp()-interval '120 seconds'
             RETURNING id",
        )
        .bind(actor.get())
        .bind(session_sha256.as_slice())
        .bind(current.revision())
        .bind(current.address_digest().as_slice())
        .bind(source.recipient_key.as_slice())
        .bind(
            source
                .registration_ip_key
                .as_ref()
                .map(|key| key.as_slice()),
        )
        .bind(source.key_binding.as_slice())
        .fetch_optional(&mut *tx)
        .await?;
        if event.is_some() {
            // A committed explicit resend permanently supersedes initial
            // delivery for this mailbox. Preserve the old source's evidence.
            sqlx::query(
                "UPDATE account_registration_mail_sources SET superseded_at=clock_timestamp()
                 WHERE user_id=$1 AND superseded_at IS NULL",
            )
            .bind(actor.get())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        event.map(|id| intent(actor.get(), id)).transpose()
    }

    /// The shared handoff acknowledges only after a committed queue receipt.
    pub async fn pending_registration_resend_intents(
        &self,
        limit: u32,
    ) -> Result<Vec<MailIntent>, sqlx::Error> {
        let rows: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT r.user_id,r.id FROM account_registration_resend_requests r
             JOIN users u ON u.id=r.user_id
             WHERE r.forwarded_at IS NULL AND u.account_state='active'
               AND r.mailbox_revision=u.mail_ownership_revision
               AND r.address_sha256=sha256(convert_to(u.email_normalized,'UTF8'))
               AND r.created_at>clock_timestamp()-interval '10 minutes'
               AND NOT EXISTS (SELECT 1 FROM account_email_ownership p
                   WHERE p.user_id=u.id AND (p.verified_at IS NOT NULL
                     OR p.expires_at>clock_timestamp()))
             ORDER BY r.id LIMIT $1",
        )
        .bind(i64::from(limit.min(100)))
        .fetch_all(self.pool())
        .await?;
        rows.into_iter()
            .map(|(user, event)| intent(user, event))
            .collect()
    }

    pub async fn mark_registration_resend_enqueued(
        &self,
        request: MailIntent,
    ) -> Result<bool, sqlx::Error> {
        if !resend(request) {
            return Ok(false);
        }
        let result = sqlx::query(
            "UPDATE account_registration_resend_requests SET forwarded_at=clock_timestamp()
             WHERE id=$1 AND user_id=$2 AND forwarded_at IS NULL
               AND created_at>clock_timestamp()-interval '10 minutes'",
        )
        .bind(request.event_id.get())
        .bind(request.recipient.get())
        .execute(self.pool())
        .await?;
        Ok(result.rows_affected() == 1)
    }

    /// Resolve only the exact current resend event, not the initial signup.
    /// The existing signer must still verify recipient and key binding.
    pub async fn resolve_registration_resend(
        &self,
        request: MailIntent,
    ) -> Result<Option<(MailboxCandidate, RegistrationMailEvidence)>, sqlx::Error> {
        if !resend(request) {
            return Ok(None);
        }
        let row: Option<SourceRow> = sqlx::query_as(
            "SELECT u.email_normalized,u.mail_ownership_revision,
                    r.recipient_key,r.registration_ip_key,r.key_binding
             FROM account_registration_resend_requests r JOIN users u ON u.id=r.user_id
             WHERE r.id=$1 AND r.user_id=$2 AND u.account_state='active'
               AND r.mailbox_revision=u.mail_ownership_revision
               AND r.address_sha256=sha256(convert_to(u.email_normalized,'UTF8'))
               AND r.created_at>clock_timestamp()-interval '10 minutes'
               AND NOT EXISTS (SELECT 1 FROM account_email_ownership p
                   WHERE p.user_id=u.id AND (p.verified_at IS NOT NULL
                     OR p.expires_at>clock_timestamp()))",
        )
        .bind(request.event_id.get())
        .bind(request.recipient.get())
        .fetch_optional(self.pool())
        .await?;
        let Some((address, revision, recipient, ip, binding)) = row else {
            return Ok(None);
        };
        let Some(candidate) = MailboxCandidate::from_account(request.recipient, &address, revision)
        else {
            return Ok(None);
        };
        Ok(Some((
            candidate,
            RegistrationMailEvidence {
                user_id: request.recipient,
                source: SignupMailSource {
                    recipient_key: digest(recipient)?,
                    registration_ip_key: ip.map(digest).transpose()?,
                    key_binding: digest(binding)?,
                },
            },
        )))
    }

    pub(super) async fn prune_registration_resend_requests(&self) -> Result<u64, sqlx::Error> {
        let result = sqlx::query(
            "WITH batch AS (SELECT id FROM account_registration_resend_requests
                WHERE created_at<=clock_timestamp()-interval '10 minutes'
                ORDER BY created_at,id LIMIT 1000 FOR UPDATE SKIP LOCKED)
             DELETE FROM account_registration_resend_requests r USING batch b WHERE r.id=b.id",
        )
        .execute(self.pool())
        .await?;
        Ok(result.rows_affected())
    }
}
