//! B-12: owner preview for a single presentation move. Never changes chapter_no.
use super::{book_guest_reading::lock_session, PgAuthoring};
use crate::services::{
    authoring::AuthorError,
    chapter_display_order::{append_order_ceiling, ranks_between, DisplayOrderError},
};
use sqlx::{Postgres, Transaction};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChapterDisplayMove {
    pub chapter_id: i64,
    pub before_chapter_id: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChapterDisplayMovePreview {
    pub book_id: i64,
    pub revision: i64,
    pub selection: ChapterDisplayMove,
    pub current_key: i64,
    pub next_key: i64,
}

pub(super) async fn owner_revision(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    book: i64,
    for_write: bool,
) -> Result<i64, AuthorError> {
    let statement = if for_write {
        "SELECT chapter_display_order_revision FROM books
         WHERE id=$1 AND owner_user_id=$2 AND NOT is_deleted AND NOT admin_hold
           AND lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
         FOR UPDATE"
    } else {
        "SELECT chapter_display_order_revision FROM books
         WHERE id=$1 AND owner_user_id=$2 AND NOT is_deleted AND NOT admin_hold
           AND lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
         FOR SHARE"
    };
    let revision = sqlx::query_scalar(statement)
        .bind(book)
        .bind(actor)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Missing)?;
    let owner: Option<i64> = sqlx::query_scalar(
        "SELECT m.user_id FROM book_members m
         JOIN users u ON u.id=m.user_id AND u.account_state='active'
         WHERE m.book_id=$1 AND m.user_id=$2 AND m.role='owner' AND m.is_active
         FOR SHARE OF m",
    )
    .bind(book)
    .bind(actor)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    owner.ok_or(AuthorError::Missing)?;
    Ok(revision)
}

async fn visible_key(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    chapter: i64,
) -> Result<i64, AuthorError> {
    sqlx::query_scalar(
        "SELECT COALESCE(display_order_key, chapter_no::BIGINT * 4294967296)
         FROM chapters WHERE id=$2 AND book_id=$1 AND NOT is_deleted AND NOT admin_hold
           AND author_draft_archived_at IS NULL
           AND visibility IN ('draft','public')
         FOR SHARE",
    )
    .bind(book)
    .bind(chapter)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?
    .ok_or(AuthorError::Missing)
}

async fn visible_id_by_number(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    chapter_no: i32,
) -> Result<i64, AuthorError> {
    sqlx::query_scalar(
        "SELECT id FROM chapters WHERE book_id=$1 AND chapter_no=$2
           AND NOT is_deleted AND NOT admin_hold AND author_draft_archived_at IS NULL
           AND visibility IN ('draft','public')
         FOR SHARE",
    )
    .bind(book)
    .bind(chapter_no)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?
    .ok_or(AuthorError::Missing)
}

async fn preview_in_transaction(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    revision: i64,
    selection: ChapterDisplayMove,
) -> Result<ChapterDisplayMovePreview, AuthorError> {
    if selection.chapter_id <= 0
        || selection.before_chapter_id == Some(selection.chapter_id)
        || selection.before_chapter_id.is_some_and(|id| id <= 0)
    {
        return Err(AuthorError::Invalid);
    }
    let current_key = visible_key(tx, book, selection.chapter_id).await?;
    let right = match selection.before_chapter_id {
        Some(id) => Some(visible_key(tx, book, id).await?),
        None => None,
    };
    let highest: Option<i32> = sqlx::query_scalar(
        "SELECT chapter_no FROM chapters WHERE book_id=$1 ORDER BY chapter_no DESC LIMIT 1",
    )
    .bind(book)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    let ceiling =
        append_order_ceiling(highest.ok_or(AuthorError::Missing)?).map_err(map_rank_error)?;
    let left: Option<i64> = sqlx::query_scalar(
        "SELECT COALESCE(display_order_key, chapter_no::BIGINT * 4294967296) AS order_key
         FROM chapters WHERE book_id=$1 AND id<>$2
           AND COALESCE(display_order_key, chapter_no::BIGINT * 4294967296) < $3
         ORDER BY order_key DESC LIMIT 1",
    )
    .bind(book)
    .bind(selection.chapter_id)
    .bind(right.unwrap_or(ceiling))
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    let next_key = if current_key > left.unwrap_or(0) && current_key < right.unwrap_or(ceiling) {
        current_key
    } else {
        ranks_between(left, right, ceiling, 1).map_err(map_rank_error)?[0]
    };
    Ok(ChapterDisplayMovePreview {
        book_id: book,
        revision,
        selection,
        current_key,
        next_key,
    })
}

pub(super) fn map_rank_error(error: DisplayOrderError) -> AuthorError {
    match error {
        DisplayOrderError::DenseInterval => AuthorError::Conflict,
        DisplayOrderError::InvalidBounds | DisplayOrderError::InvalidSelection => {
            AuthorError::Invalid
        }
    }
}

impl PgAuthoring {
    pub async fn preview_owned_chapter_display_move(
        &self,
        actor: i64,
        book: i64,
        selection: ChapterDisplayMove,
    ) -> Result<ChapterDisplayMovePreview, AuthorError> {
        if actor <= 0 || book <= 0 {
            return Err(AuthorError::Missing);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let revision = owner_revision(&mut tx, actor, book, false).await?;
        let preview = preview_in_transaction(&mut tx, book, revision, selection).await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(preview)
    }

    /// Resolve author-facing number labels within this Book only; the result
    /// uses immutable IDs and can never be applied by number.
    pub async fn preview_owned_chapter_display_move_by_number(
        &self,
        actor: i64,
        book: i64,
        chapter_no: i32,
        before_no: Option<i32>,
    ) -> Result<ChapterDisplayMovePreview, AuthorError> {
        if actor <= 0 || book <= 0 {
            return Err(AuthorError::Missing);
        }
        if chapter_no <= 0 || before_no == Some(chapter_no) || before_no.is_some_and(|no| no <= 0) {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let revision = owner_revision(&mut tx, actor, book, false).await?;
        let chapter_id = visible_id_by_number(&mut tx, book, chapter_no).await?;
        let before_chapter_id = match before_no {
            Some(no) => Some(visible_id_by_number(&mut tx, book, no).await?),
            None => None,
        };
        let selection = ChapterDisplayMove {
            chapter_id,
            before_chapter_id,
        };
        let preview = preview_in_transaction(&mut tx, book, revision, selection).await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(preview)
    }

    /// The caller must expose this only with readers using the same display order.
    /// No chapter body, canonical number, published state, or right is modified.
    pub async fn apply_owned_chapter_display_move(
        &self,
        actor: i64,
        digest: &[u8; 32],
        expected: ChapterDisplayMovePreview,
    ) -> Result<i64, AuthorError> {
        if actor <= 0 || expected.book_id <= 0 || expected.revision < 0 {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        if lock_session(&mut tx, digest).await? != actor {
            return Err(AuthorError::Forbidden);
        }
        let book = expected.book_id;
        let revision = owner_revision(&mut tx, actor, book, true).await?;
        if expected.revision != revision {
            return Err(AuthorError::Conflict);
        }
        let current = preview_in_transaction(&mut tx, book, revision, expected.selection).await?;
        if current != expected {
            return Err(AuthorError::Conflict);
        }
        if current.next_key == current.current_key {
            tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
            return Ok(revision);
        }

        let moved = sqlx::query(
            "UPDATE chapters SET display_order_key=$3
             WHERE book_id=$1 AND id=$2 AND NOT is_deleted AND NOT admin_hold
               AND author_draft_archived_at IS NULL
               AND COALESCE(display_order_key, chapter_no::BIGINT * 4294967296)=$4",
        )
        .bind(book)
        .bind(current.selection.chapter_id)
        .bind(current.next_key)
        .bind(current.current_key)
        .execute(&mut *tx)
        .await
        .map_err(|error| match error {
            sqlx::Error::Database(ref db) if db.code().as_deref() == Some("23505") => {
                AuthorError::Conflict
            }
            _ => AuthorError::Unavailable,
        })?;
        if moved.rows_affected() != 1 {
            return Err(AuthorError::Conflict);
        }
        let committed_revision = sqlx::query_scalar(
            "UPDATE books SET chapter_display_order_revision=chapter_display_order_revision+1
             WHERE id=$1 AND chapter_display_order_revision=$2
             RETURNING chapter_display_order_revision",
        )
        .bind(book)
        .bind(revision)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Conflict)?;
        sqlx::query(
            "INSERT INTO book_chapter_display_order_audit
                (book_id,revision,actor_user_id,chapter_id,before_chapter_id,old_key,new_key)
             VALUES ($1,$2,$3,$4,$5,$6,$7)",
        )
        .bind(book)
        .bind(committed_revision)
        .bind(actor)
        .bind(current.selection.chapter_id)
        .bind(current.selection.before_chapter_id)
        .bind(current.current_key)
        .bind(current.next_key)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(committed_revision)
    }
}
