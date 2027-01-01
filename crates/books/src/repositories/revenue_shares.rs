//! B-10: one B-owned atomic schedule mutation. No per-member share PATCH.
//!
//! Shares are distinct from Book role/ACL and from D's actual earnings.
//! The Book FOR UPDATE lock is the same lock held by S030 owner transfer;
//! D checkout holds FOR SHARE on the Book through settlement.
use super::book_step_up::{consume_book_step_up, BookStepUpScope};
use crate::domain::shares::{validate_schedule, RevenueShareError, ShareAssignment};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Transaction};

const SHARES_SCOPE: &str = "book.revenue.shares.v1";

/// Stable digest of the full, canonical 100% financial revision. An A-issued
/// proof is bound to the precise schedule and reason, not merely the Book.
pub fn revenue_share_payload_digest(
    actor: i64,
    book: i64,
    revision: i64,
    assignments: &[ShareAssignment],
    reason: &str,
) -> Result<[u8; 32], RevenueShareError> {
    let shares = validate_schedule(assignments)?;
    let mut digest = Sha256::new();
    digest.update(SHARES_SCOPE.as_bytes());
    digest.update(actor.to_be_bytes());
    digest.update(book.to_be_bytes());
    digest.update(revision.to_be_bytes());
    digest.update((reason.len() as u64).to_be_bytes());
    digest.update(reason.as_bytes());
    digest.update((shares.len() as u64).to_be_bytes());
    for row in &shares {
        digest.update(row.user_id.to_be_bytes());
        digest.update(row.share_percent.to_be_bytes());
    }
    Ok(digest.finalize().into())
}

#[derive(Clone)]
pub struct PgRevenueShares {
    pool: PgPool,
}

enum Authority<'a> {
    Internal,
    LiveSession(&'a [u8; 32]),
    StepUp(&'a [u8; 32], &'a str),
}

impl PgRevenueShares {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Compatibility path for callers carrying a one-time proof.
    pub async fn replace_schedule_verified(
        &self,
        actor_id: i64,
        book_id: i64,
        expected_revision: i64,
        assignments: &[ShareAssignment],
        reason: &str,
        confirmation: (&[u8; 32], &str),
    ) -> Result<i64, RevenueShareError> {
        self.replace_schedule_inner(
            actor_id,
            book_id,
            expected_revision,
            assignments,
            reason,
            Authority::StepUp(confirmation.0, confirmation.1),
        )
        .await
    }

    pub async fn replace_schedule(
        &self,
        actor_id: i64,
        book_id: i64,
        expected_revision: i64,
        assignments: &[ShareAssignment],
        reason: &str,
    ) -> Result<i64, RevenueShareError> {
        self.replace_schedule_inner(
            actor_id,
            book_id,
            expected_revision,
            assignments,
            reason,
            Authority::Internal,
        )
        .await
    }

    /// S030: the owner form binds the edit to the current live session.
    pub async fn replace_schedule_in_session(
        &self,
        actor_id: i64,
        book_id: i64,
        expected_revision: i64,
        assignments: &[ShareAssignment],
        reason: &str,
        session: &[u8; 32],
    ) -> Result<i64, RevenueShareError> {
        self.replace_schedule_inner(
            actor_id,
            book_id,
            expected_revision,
            assignments,
            reason,
            Authority::LiveSession(session),
        )
        .await
    }

    async fn replace_schedule_inner(
        &self,
        actor_id: i64,
        book_id: i64,
        expected_revision: i64,
        assignments: &[ShareAssignment],
        reason: &str,
        proof: Authority<'_>,
    ) -> Result<i64, RevenueShareError> {
        let shares = validate_schedule(assignments)?;
        if actor_id <= 0
            || book_id <= 0
            || expected_revision < 1
            || reason.is_empty()
            || reason.trim() != reason
            || reason.chars().count() > 160
        {
            return Err(RevenueShareError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| RevenueShareError::Unavailable)?;

        if let Authority::LiveSession(digest) = proof {
            // Credential rotation locks the account before its sessions.
            let active: Option<i64> = sqlx::query_scalar(
                "SELECT id FROM users WHERE id=$1 AND account_state='active' FOR SHARE",
            )
            .bind(actor_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| RevenueShareError::Unavailable)?;
            let session: Option<i64> = sqlx::query_scalar(
                "SELECT user_id FROM sessions WHERE user_id=$1 AND token_hash=$2
                   AND revoked_at IS NULL AND expires_at>clock_timestamp() FOR SHARE",
            )
            .bind(actor_id)
            .bind(digest.as_slice())
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| RevenueShareError::Unavailable)?;
            if active != Some(actor_id) || session != active {
                return Err(RevenueShareError::Forbidden);
            }
        } else if let Authority::StepUp(session_digest, step_up_token) = proof {
            let payload = revenue_share_payload_digest(
                actor_id,
                book_id,
                expected_revision,
                &shares,
                reason,
            )?;
            if !consume_book_step_up(
                &mut tx,
                actor_id,
                session_digest,
                step_up_token,
                book_id,
                expected_revision,
                BookStepUpScope {
                    name: SHARES_SCOPE,
                    payload_digest: &payload,
                },
            )
            .await
            .map_err(|_| RevenueShareError::Unavailable)?
            {
                return Err(RevenueShareError::Forbidden);
            }
        }

        let owned: Option<i64> = sqlx::query_scalar(
            "SELECT b.id FROM books b
             WHERE b.id=$1 AND b.owner_user_id=$2
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND b.visibility_status<>'blocked'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND EXISTS (
                 SELECT 1 FROM book_members m
                 WHERE m.book_id=b.id AND m.user_id=$2
                   AND m.is_active AND m.role='owner'
               )
             FOR UPDATE OF b",
        )
        .bind(book_id)
        .bind(actor_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| RevenueShareError::Unavailable)?;
        if owned != Some(book_id) {
            return Err(RevenueShareError::Forbidden);
        }

        let current: Option<i64> = sqlx::query_scalar(
            "SELECT current_revision FROM revenue_share_states
             WHERE book_id=$1 FOR UPDATE",
        )
        .bind(book_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| RevenueShareError::Unavailable)?;
        let current = current.ok_or(RevenueShareError::Missing)?;
        if current != expected_revision {
            return Err(RevenueShareError::Conflict);
        }

        let recipients: Vec<i64> = shares.iter().map(|s| s.user_id).collect();
        let eligible: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM book_members
             WHERE book_id=$1 AND is_active AND user_id=ANY($2)",
        )
        .bind(book_id)
        .bind(&recipients)
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| RevenueShareError::Unavailable)?;
        if i64::try_from(shares.len()).ok() != Some(eligible) {
            return Err(RevenueShareError::InactiveRecipient);
        }

        let next = append_revision(&mut tx, actor_id, book_id, current, &shares, reason).await?;
        queue_changes(&mut tx, book_id, current, next).await?;
        tx.commit()
            .await
            .map_err(|_| RevenueShareError::Unavailable)?;
        Ok(next)
    }
}

/// Caller holds the Book and revenue state locks. Never modify previous lines.
async fn append_revision(
    tx: &mut Transaction<'_, Postgres>,
    actor_id: i64,
    book_id: i64,
    current: i64,
    shares: &[ShareAssignment],
    reason: &str,
) -> Result<i64, RevenueShareError> {
    let next = current.checked_add(1).ok_or(RevenueShareError::Invalid)?;
    sqlx::query(
        "INSERT INTO revenue_share_versions
         (book_id,revision,changed_by_user_id,reason)
         VALUES($1,$2,$3,$4)",
    )
    .bind(book_id)
    .bind(next)
    .bind(actor_id)
    .bind(reason)
    .execute(&mut **tx)
    .await
    .map_err(|_| RevenueShareError::Unavailable)?;

    for assignment in shares {
        sqlx::query(
            "INSERT INTO revenue_share_assignments
             (book_id,revision,user_id,share_percent)
             VALUES($1,$2,$3,$4)",
        )
        .bind(book_id)
        .bind(next)
        .bind(assignment.user_id)
        .bind(assignment.share_percent)
        .execute(&mut **tx)
        .await
        .map_err(|_| RevenueShareError::Unavailable)?;
    }

    let updated: Option<i64> = sqlx::query_scalar(
        "UPDATE revenue_share_states SET current_revision=$2,updated_at=now()
         WHERE book_id=$1 AND current_revision=$3
         RETURNING current_revision",
    )
    .bind(book_id)
    .bind(next)
    .bind(current)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| RevenueShareError::Unavailable)?;
    if updated != Some(next) {
        return Err(RevenueShareError::Conflict);
    }
    Ok(next)
}

/// The recipient has already been promoted in this transaction. Fold any
/// existing recipient share into the new schedule, including a zero-share owner.
pub(super) async fn transfer_schedule(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    from: i64,
    to: i64,
    revision: i64,
) -> Result<i64, RevenueShareError> {
    let rows: Vec<(i64, i16)> = sqlx::query_as(
        "SELECT CASE WHEN user_id=$3 THEN $4 ELSE user_id END AS recipient,
                SUM(share_percent)::smallint
         FROM revenue_share_assignments WHERE book_id=$1 AND revision=$2
         GROUP BY 1 ORDER BY 1",
    )
    .bind(book)
    .bind(revision)
    .bind(from)
    .bind(to)
    .fetch_all(&mut **tx)
    .await
    .map_err(|_| RevenueShareError::Unavailable)?;
    let shares: Vec<_> = rows
        .into_iter()
        .map(|(user_id, share_percent)| ShareAssignment {
            user_id,
            share_percent,
        })
        .collect();
    let shares = validate_schedule(&shares)?;
    append_revision(tx, from, book, revision, &shares, "owner_transfer").await
}

/// Enqueue only the users whose effective share changed, including a change
/// to zero. No reason, nickname or economic values in the shared event.
async fn queue_changes(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    previous: i64,
    next: i64,
) -> Result<(), RevenueShareError> {
    sqlx::query(
        "WITH changed AS (
           SELECT user_id FROM revenue_share_assignments
           WHERE book_id=$1 AND revision IN ($2,$3)
           GROUP BY user_id
           HAVING SUM(CASE WHEN revision=$3 THEN share_percent ELSE -share_percent END)<>0
         )
         INSERT INTO outbox_events
           (event_type,schema_version,aggregate_kind,aggregate_id,dedupe_key,payload,required_consumers)
         SELECT 'book.revenue.changed',1,'book',$1,
                'book-revenue:' || $1::bigint || ':' || $3::bigint || ':' || user_id,
                jsonb_build_object('actor_user_id',0,'recipient_user_id',user_id,
                                   'object_id',$1::bigint,'revision',$3::bigint),
                ARRAY['user_notifications']::text[]
         FROM changed ON CONFLICT(dedupe_key) DO NOTHING",
    )
    .bind(book)
    .bind(previous)
    .bind(next)
    .execute(&mut **tx)
    .await
    .map_err(|_| RevenueShareError::Unavailable)?;
    Ok(())
}
