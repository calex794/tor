//! Account-owned mailbox verification. Never creates a login session or sends mail.
use super::PgAccounts;
use crate::{domain::email::delivery_address, services::security::session_token_digest};
use tor_contracts::auth::UserId;

/// Private delivery candidate. No Debug/serialization and no client-supplied mailbox.
pub struct MailboxCandidate {
    user_id: UserId,
    address_sha256: [u8; 32],
    revision: i64,
    transport: String,
}

impl MailboxCandidate {
    pub(super) fn from_account(user_id: UserId, address: &str, revision: i64) -> Option<Self> {
        Some(Self {
            user_id,
            address_sha256: session_token_digest(address),
            revision,
            transport: delivery_address(address).ok()?,
        })
    }

    pub fn transport_address(&self) -> &str {
        &self.transport
    }

    /// The canonical worker binds proof issuance to this non-reused revision.
    pub fn revision(&self) -> i64 {
        self.revision
    }

    /// Server-only evidence for the exact stored account identity. The
    /// normalized account domain may differ from its ASCII SMTP spelling.
    pub fn address_digest(&self) -> &[u8; 32] {
        &self.address_sha256
    }

    /// Compare only private, account-owned facts, not a posted address.
    pub fn same_mailbox(&self, other: &Self) -> bool {
        self.user_id == other.user_id
            && self.revision == other.revision
            && self.address_sha256 == other.address_sha256
            && self.transport == other.transport
    }
}

impl PgAccounts {
    /// Resolve only the active account's current address. This is not ownership proof.
    pub async fn mailbox_candidate(
        &self,
        user_id: UserId,
    ) -> Result<Option<MailboxCandidate>, sqlx::Error> {
        let row: Option<(String, i64)> = sqlx::query_as(
            "SELECT email_normalized,mail_ownership_revision
             FROM users WHERE id=$1 AND account_state='active'",
        )
        .bind(user_id.get())
        .fetch_optional(self.pool())
        .await?;
        Ok(row.and_then(|(address, revision)| {
            MailboxCandidate::from_account(user_id, &address, revision)
        }))
    }

    /// Only a live authenticated session may consume its own proof.
    /// Lock account, then session, then proof; a revoked session cannot
    /// win a race against logout or credential rotation. No login side effect.
    pub async fn consume_email_ownership_proof(
        &self,
        actor: UserId,
        session_sha256: &[u8; 32],
        challenge_sha256: &[u8; 32],
    ) -> Result<bool, sqlx::Error> {
        self.consume_email_proof_inner(actor, Some(session_sha256), challenge_sha256)
            .await
    }

    /// Explicit cross-device confirmation using only the mailbox proof.
    /// No client-provided account ID or session creation.
    pub async fn consume_email_ownership_by_token(
        &self,
        challenge_sha256: &[u8; 32],
    ) -> Result<bool, sqlx::Error> {
        let owner: Option<i64> = sqlx::query_scalar(
            "SELECT user_id FROM account_email_ownership
             WHERE challenge_sha256=$1 AND verified_at IS NULL
               AND expires_at>clock_timestamp()",
        )
        .bind(challenge_sha256.as_slice())
        .fetch_optional(self.pool())
        .await?;
        let Some(actor) = owner.and_then(|id| UserId::new(id).ok()) else {
            return Ok(false);
        };
        // This lookup conveys no authority by itself. Lock account first,
        // then recheck the exact proof and current mailbox before writing.
        self.consume_email_proof_inner(actor, None, challenge_sha256)
            .await
    }

    async fn consume_email_proof_inner(
        &self,
        actor: UserId,
        session_sha256: Option<&[u8; 32]>,
        challenge_sha256: &[u8; 32],
    ) -> Result<bool, sqlx::Error> {
        let mut tx = self.pool().begin().await?;
        let current: Option<(String, i64)> = sqlx::query_as(
            "SELECT email_normalized,mail_ownership_revision
             FROM users WHERE id=$1 AND account_state='active' FOR UPDATE",
        )
        .bind(actor.get())
        .fetch_optional(&mut *tx)
        .await?;
        let Some((current, revision)) = current else {
            return Ok(false);
        };
        if let Some(session) = session_sha256 {
            let live: Option<i64> = sqlx::query_scalar(
                "SELECT user_id FROM sessions WHERE user_id=$1 AND token_hash=$2
                 AND revoked_at IS NULL AND expires_at>clock_timestamp() FOR UPDATE",
            )
            .bind(actor.get())
            .bind(session.as_slice())
            .fetch_optional(&mut *tx)
            .await?;
            if live.is_none() {
                return Ok(false);
            }
        }
        let consumed: Option<i64> = sqlx::query_scalar(
            "UPDATE account_email_ownership
             SET verified_at=statement_timestamp(),challenge_sha256=NULL,expires_at=NULL
             WHERE user_id=$1 AND address_sha256=$2 AND challenge_sha256=$3
               AND mailbox_revision=$4 AND verified_at IS NULL AND expires_at>clock_timestamp()
               AND ($5::bytea IS NULL OR EXISTS (
                   SELECT 1 FROM sessions s WHERE s.user_id=$1 AND s.token_hash=$5
                     AND s.revoked_at IS NULL AND s.expires_at>clock_timestamp()))
             RETURNING user_id",
        )
        .bind(actor.get())
        .bind(session_token_digest(&current).as_slice())
        .bind(challenge_sha256.as_slice())
        .bind(revision)
        .bind(session_sha256.map(|digest| digest.as_slice()))
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(consumed.is_some())
    }

    /// Resolve a verified transport mailbox for the exact revision recorded
    /// on the committed support event. A later re-verification cannot make
    /// an older event eligible. Address and revision share one DB snapshot.
    pub async fn verified_mailbox_candidate(
        &self,
        actor: UserId,
        expected_revision: i64,
    ) -> Result<Option<MailboxCandidate>, sqlx::Error> {
        if expected_revision <= 0 {
            return Ok(None);
        }
        self.verified_mailbox(actor, Some(expected_revision)).await
    }

    /// A saved address, DNS routing or reader-news subscription never
    /// substitutes for mailbox ownership.
    pub async fn verified_mail_delivery_address(
        &self,
        actor: UserId,
    ) -> Result<Option<String>, sqlx::Error> {
        Ok(self
            .verified_mailbox(actor, None)
            .await?
            .map(|candidate| candidate.transport))
    }

    async fn verified_mailbox(
        &self,
        actor: UserId,
        expected_revision: Option<i64>,
    ) -> Result<Option<MailboxCandidate>, sqlx::Error> {
        let row: Option<(String, i64)> = sqlx::query_as(
            "SELECT u.email_normalized,u.mail_ownership_revision FROM users u
             JOIN account_email_ownership p ON p.user_id=u.id
             WHERE u.id=$1 AND u.account_state='active' AND p.verified_at IS NOT NULL
               AND p.address_sha256=sha256(convert_to(u.email_normalized,'UTF8'))
               AND p.mailbox_revision=u.mail_ownership_revision
               AND ($2::bigint IS NULL OR u.mail_ownership_revision=$2)",
        )
        .bind(actor.get())
        .bind(expected_revision)
        .fetch_optional(self.pool())
        .await?;
        Ok(row.and_then(|(address, revision)| {
            MailboxCandidate::from_account(actor, &address, revision)
        }))
    }
}
