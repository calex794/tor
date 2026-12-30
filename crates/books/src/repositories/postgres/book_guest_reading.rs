//! AUTH-READ: audited owner-scoped policy persistence, not reader authorization.
//! The open-only preparation command cannot activate restricted reading.
//! General admission requires the exact operator-installed database scope.
use super::PgAuthoring;
use crate::services::authoring::AuthorError;
use sqlx::{Postgres, Transaction};
use tor_contracts::guest_reading::GuestReadingPolicy;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ManagedGuestReading {
    pub policy: GuestReadingPolicy,
    pub revision: i64,
}

type Stored = (String, i32, i16, i64);

fn decode(row: Stored) -> Result<ManagedGuestReading, AuthorError> {
    if row.3 < 0 {
        return Err(AuthorError::Unavailable);
    }
    Ok(ManagedGuestReading {
        policy: GuestReadingPolicy::from_db(&row.0, row.1, row.2)
            .map_err(|_| AuthorError::Unavailable)?,
        revision: row.3,
    })
}

pub(super) async fn lock_session(
    tx: &mut Transaction<'_, Postgres>,
    digest: &[u8; 32],
) -> Result<i64, AuthorError> {
    let actor: i64 = sqlx::query_scalar("SELECT user_id FROM sessions WHERE token_hash=$1")
        .bind(digest.as_slice())
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Forbidden)?;
    // A: account first, then session, matching password rotation/revocation.
    let account: Option<i64> =
        sqlx::query_scalar("SELECT id FROM users WHERE id=$1 AND account_state='active' FOR SHARE")
            .bind(actor)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
    if account.is_none() {
        return Err(AuthorError::Forbidden);
    }
    let live: Option<i64> = sqlx::query_scalar(
        "SELECT user_id FROM sessions WHERE token_hash=$1 AND user_id=$2
           AND revoked_at IS NULL AND expires_at>clock_timestamp() FOR SHARE",
    )
    .bind(digest.as_slice())
    .bind(actor)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    live.ok_or(AuthorError::Forbidden)
}

// The marker is a validated CHECK, not permission to run DDL from the app.
// Absence is the normal closed/single-book state; an invalid marker must
// never silently admit all books. The original domain constraint remains.
const GENERAL_SCOPE_SQL: &str = "
    SELECT c.contype='c' AND c.convalidated AND c.conenforced
       AND NOT c.connoinherit
       AND pg_catalog.pg_get_expr(c.conbin,c.conrelid) =
           '((guest_read_mode = ''open''::text) OR (guest_read_mode = ''login_preview''::text))'
       AND NOT EXISTS (
           SELECT 1 FROM pg_catalog.pg_constraint other
           WHERE other.conrelid=c.conrelid
             AND other.conname IN ('books_guest_read_rollout_closed','books_guest_read_pilot_scope')
       )
    FROM pg_catalog.pg_constraint c
    WHERE c.conrelid=pg_catalog.to_regclass('public.books')
      AND c.conname='books_guest_read_general_scope'";

pub(super) async fn general_scope_in_tx(
    tx: &mut Transaction<'_, Postgres>,
) -> Result<bool, AuthorError> {
    sqlx::query_scalar::<_, bool>(GENERAL_SCOPE_SQL)
        .fetch_optional(&mut **tx)
        .await
        .map(|scope| scope == Some(true))
        .map_err(|_| AuthorError::Unavailable)
}

impl PgAuthoring {
    /// None: general scope not installed. Some(false): invalid catalog state.
    pub async fn probe_guest_reading_general_scope(&self) -> Result<Option<bool>, AuthorError> {
        sqlx::query_scalar::<_, bool>(GENERAL_SCOPE_SQL)
            .fetch_optional(&self.pool)
            .await
            .map_err(|_| AuthorError::Unavailable)
    }

    /// Read-only startup probe; does not lift the rollout fence or authorize readers.
    pub async fn probe_guest_reading_pilot(&self, book_id: i64) -> Result<bool, AuthorError> {
        sqlx::query_scalar::<_, bool>(
            "SELECT NOT EXISTS (
                 SELECT 1 FROM pg_catalog.pg_constraint
                 WHERE conrelid='public.books'::regclass
                   AND conname IN ('books_guest_read_rollout_closed','books_guest_read_general_scope')
             ) AND EXISTS (
                 SELECT 1 FROM pg_catalog.pg_constraint c
                 WHERE c.conrelid='public.books'::regclass
                   AND c.conname='books_guest_read_pilot_scope'
                   AND c.contype='c' AND c.convalidated AND c.conenforced
                   AND NOT c.connoinherit
                   AND pg_catalog.pg_get_expr(c.conbin,c.conrelid) =
                       pg_catalog.format(
                           '((guest_read_mode = ''open''::text) OR (id = %L::bigint))',
                           $1::bigint
                       )
             ) AND EXISTS (
                 SELECT 1 FROM public.books
                 WHERE id=$1 AND visibility='public' AND visibility_status='active'
                   AND access_level='basic' AND NOT admin_hold AND NOT is_deleted
                   AND lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
             )",
        )
        .bind(book_id)
        .fetch_one(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)
    }

    pub async fn manageable_guest_reading(
        &self,
        digest: &[u8; 32],
        book_id: i64,
    ) -> Result<Option<ManagedGuestReading>, AuthorError> {
        self.guest_reading_view(digest, book_id, None).await
    }

    /// Safe before rollout: the owner can prepare settings for an open book,
    /// including a new private draft waiting for registration review.
    pub async fn preparable_guest_reading(
        &self,
        actor: i64,
        digest: &[u8; 32],
        book_id: i64,
    ) -> Result<Option<ManagedGuestReading>, AuthorError> {
        self.guest_reading_view(digest, book_id, Some(actor)).await
    }

    async fn guest_reading_view(
        &self,
        digest: &[u8; 32],
        book_id: i64,
        preparing_actor: Option<i64>,
    ) -> Result<Option<ManagedGuestReading>, AuthorError> {
        if book_id <= 0 {
            return Ok(None);
        }
        let row: Option<Stored> = sqlx::query_as(
            "SELECT b.guest_read_mode,b.guest_open_through_chapter_no,
                    b.guest_preview_percent,b.guest_policy_revision
             FROM books b
             JOIN book_members m ON m.book_id=b.id AND m.user_id=b.owner_user_id
             JOIN users u ON u.id=m.user_id
             JOIN sessions s ON s.user_id=u.id AND s.token_hash=$2
             WHERE b.id=$1 AND NOT b.admin_hold AND NOT b.is_deleted
               AND (b.visibility_status='active' OR
                    (b.visibility='draft' AND b.visibility_status='pending_moderation'))
               AND ($3::bigint IS NULL OR (u.id=$3 AND b.guest_read_mode='open'))
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND m.role='owner' AND m.is_active AND u.account_state='active'
               AND s.revoked_at IS NULL AND s.expires_at>clock_timestamp()",
        )
        .bind(book_id)
        .bind(digest.as_slice())
        .bind(preparing_actor)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        row.map(decode).transpose()
    }

    /// Owner CAS. HTTP callers must hold the admitted editor capability.
    /// No chapter or financial write is performed.
    pub async fn replace_guest_reading(
        &self,
        digest: &[u8; 32],
        book_id: i64,
        expected_revision: i64,
        requested: GuestReadingPolicy,
    ) -> Result<ManagedGuestReading, AuthorError> {
        self.replace_guest_reading_inner(digest, book_id, expected_revision, requested, None)
            .await
    }

    /// This deliberately cannot activate login_preview, even after the SQL
    /// fence is lifted. Both current and requested modes must remain open.
    pub async fn prepare_guest_reading(
        &self,
        actor: i64,
        digest: &[u8; 32],
        book_id: i64,
        expected_revision: i64,
        requested: GuestReadingPolicy,
    ) -> Result<ManagedGuestReading, AuthorError> {
        if requested.mode() != "open" {
            return Err(AuthorError::Forbidden);
        }
        self.replace_guest_reading_inner(digest, book_id, expected_revision, requested, Some(actor))
            .await
    }

    async fn replace_guest_reading_inner(
        &self,
        digest: &[u8; 32],
        book_id: i64,
        expected_revision: i64,
        requested: GuestReadingPolicy,
        preparing_actor: Option<i64>,
    ) -> Result<ManagedGuestReading, AuthorError> {
        if book_id <= 0 || expected_revision < 0 {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let actor = lock_session(&mut tx, digest).await?;
        let saved = replace_guest_reading_in_tx(
            &mut tx,
            digest,
            actor,
            book_id,
            expected_revision,
            requested,
            preparing_actor,
        )
        .await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(saved)
    }
}

/// The same guarded policy writer can participate in a larger owner transaction.
pub(super) async fn replace_guest_reading_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    digest: &[u8; 32],
    actor: i64,
    book_id: i64,
    expected_revision: i64,
    requested: GuestReadingPolicy,
    preparing_actor: Option<i64>,
) -> Result<ManagedGuestReading, AuthorError> {
    if book_id <= 0 || expected_revision < 0 {
        return Err(AuthorError::Invalid);
    }
    if preparing_actor.is_some() && requested.mode() != "open" {
        return Err(AuthorError::Forbidden);
    }
    if preparing_actor.is_some_and(|expected| expected != actor) {
        return Err(AuthorError::Forbidden);
    }
    // B: Book before membership, matching owner transfer and revocation.
    let row: Stored = sqlx::query_as(
        "SELECT guest_read_mode,guest_open_through_chapter_no,
                guest_preview_percent,guest_policy_revision
         FROM books WHERE id=$1 AND owner_user_id=$2
           AND NOT admin_hold AND NOT is_deleted
           AND (visibility_status='active' OR
                (visibility='draft' AND visibility_status='pending_moderation'))
           AND ($3::bigint IS NULL OR guest_read_mode='open')
           AND lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
         FOR UPDATE",
    )
    .bind(book_id)
    .bind(actor)
    .bind(preparing_actor)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?
    .ok_or(AuthorError::Missing)?;
    let owner: Option<i64> = sqlx::query_scalar(
        "SELECT user_id FROM book_members WHERE book_id=$1 AND user_id=$2
           AND role='owner' AND is_active FOR SHARE",
    )
    .bind(book_id)
    .bind(actor)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if owner.is_none() {
        return Err(AuthorError::Missing);
    }
    let current = decode(row)?;
    if current.revision != expected_revision {
        return Err(AuthorError::Conflict);
    }
    write_policy_change(tx, digest, actor, book_id, current, requested).await
}

/// Both owner CAS and initial registration use one audited policy write.
/// Caller has already locked the live account/session and established ownership
/// (or just inserted a new, private book belonging to that actor).
pub(super) async fn write_policy_change(
    tx: &mut Transaction<'_, Postgres>,
    digest: &[u8; 32],
    actor: i64,
    book_id: i64,
    current: ManagedGuestReading,
    requested: GuestReadingPolicy,
) -> Result<ManagedGuestReading, AuthorError> {
    if current.policy == requested {
        return Ok(current);
    }
    let expected_revision = current.revision;
    let revision = expected_revision
        .checked_add(1)
        .ok_or(AuthorError::Conflict)?;
    let result = sqlx::query(
        "UPDATE books SET guest_read_mode=$3,guest_open_through_chapter_no=$4,
                guest_preview_percent=$5,guest_policy_revision=$6
         WHERE id=$1 AND guest_policy_revision=$2
           AND EXISTS(SELECT 1 FROM sessions WHERE token_hash=$7 AND user_id=$8
                       AND revoked_at IS NULL AND expires_at>clock_timestamp())",
    )
    .bind(book_id)
    .bind(expected_revision)
    .bind(requested.mode())
    .bind(requested.open_through())
    .bind(requested.preview_percent())
    .bind(revision)
    .bind(digest.as_slice())
    .bind(actor)
    .execute(&mut **tx)
    .await
    .map_err(|error| {
        if matches!(
            error.as_database_error().and_then(|db| db.constraint()),
            Some("books_guest_read_rollout_closed" | "books_guest_read_pilot_scope")
        ) {
            AuthorError::Forbidden
        } else {
            AuthorError::Unavailable
        }
    })?;
    if result.rows_affected() != 1 {
        return Err(AuthorError::Conflict);
    }
    sqlx::query(
        "INSERT INTO book_guest_read_policy_events
             (book_id,revision,actor_id,old_mode,new_mode,old_open_through,
              new_open_through,old_preview_percent,new_preview_percent)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)",
    )
    .bind(book_id)
    .bind(revision)
    .bind(actor)
    .bind(current.policy.mode())
    .bind(requested.mode())
    .bind(current.policy.open_through())
    .bind(requested.open_through())
    .bind(current.policy.preview_percent())
    .bind(requested.preview_percent())
    .execute(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    Ok(ManagedGuestReading {
        policy: requested,
        revision,
    })
}
