//! B-12: owner preview for a single presentation move. Never changes chapter_no.
use super::PgAuthoring;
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

async fn owner_revision(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    book: i64,
) -> Result<i64, AuthorError> {
    let revision = sqlx::query_scalar(
        "SELECT chapter_display_order_revision FROM books
         WHERE id=$1 AND owner_user_id=$2 AND NOT is_deleted AND NOT admin_hold
           AND lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
         FOR SHARE",
    )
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

async fn preview_in_transaction(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    revision: i64,
    selection: ChapterDisplayMove,
) -> Result<ChapterDisplayMovePreview, AuthorError> {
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

fn map_rank_error(error: DisplayOrderError) -> AuthorError {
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
        if selection.chapter_id <= 0
            || selection.before_chapter_id == Some(selection.chapter_id)
            || selection.before_chapter_id.is_some_and(|id| id <= 0)
        {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let revision = owner_revision(&mut tx, actor, book).await?;
        let preview = preview_in_transaction(&mut tx, book, revision, selection).await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(preview)
    }
}
