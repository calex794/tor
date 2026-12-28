//! B-12: grouped display moves and latest-only undo. No canonical rows change.
use super::{
    book_display_order::{map_rank_error, owner_revision},
    book_guest_reading::lock_session,
    PgAuthoring,
};
use crate::services::{
    authoring::AuthorError,
    chapter_display_order::{append_order_ceiling, group_destination_keys, MAX_MOVE_GROUP},
};
use sqlx::{Postgres, Transaction};
mod numbered;
pub use numbered::{ChapterGroupNumberSelection, NumberedGroupPreview, NumberedRankChange};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChapterDisplayGroupCommand {
    Move {
        chapter_ids: Vec<i64>,
        before_chapter_id: Option<i64>,
    },
    UndoLatest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterDisplayRankChange {
    pub chapter_id: i64,
    pub current_key: i64,
    pub next_key: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterDisplayGroupPreview {
    pub book_id: i64,
    pub revision: i64,
    pub command: ChapterDisplayGroupCommand,
    pub changes: Vec<ChapterDisplayRankChange>,
}

async fn selected_ranks(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    ids: &[i64],
) -> Result<Vec<(i64, i64)>, AuthorError> {
    let rows = sqlx::query_as(
        "SELECT id,COALESCE(display_order_key,chapter_no::BIGINT * 4294967296) AS rank
         FROM chapters WHERE book_id=$1 AND id=ANY($2) AND NOT is_deleted AND NOT admin_hold
           AND author_draft_archived_at IS NULL
           AND visibility IN ('draft','public')
         ORDER BY rank FOR SHARE",
    )
    .bind(book)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if rows.len() != ids.len() {
        return Err(AuthorError::Missing);
    }
    Ok(rows)
}

async fn move_plan(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    ids: &[i64],
    before: Option<i64>,
) -> Result<Vec<ChapterDisplayRankChange>, AuthorError> {
    let mut distinct = ids.to_vec();
    distinct.sort_unstable();
    distinct.dedup();
    if !(2..=MAX_MOVE_GROUP).contains(&ids.len())
        || ids.len() != distinct.len()
        || ids.iter().any(|id| *id <= 0)
        || before.is_some_and(|id| id <= 0 || ids.contains(&id))
    {
        return Err(AuthorError::Invalid);
    }
    let members = selected_ranks(tx, book, ids).await?;
    let right = if let Some(id) = before {
        Some(selected_ranks(tx, book, &[id]).await?[0].1)
    } else {
        None
    };
    let highest = sqlx::query_scalar(
        "SELECT chapter_no FROM chapters WHERE book_id=$1 ORDER BY chapter_no DESC LIMIT 1",
    )
    .bind(book)
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    let ceiling = append_order_ceiling(highest).map_err(map_rank_error)?;
    let left = sqlx::query_scalar(
        "SELECT COALESCE(display_order_key,chapter_no::BIGINT * 4294967296) AS rank
         FROM chapters WHERE book_id=$1 AND NOT (id=ANY($2))
           AND COALESCE(display_order_key,chapter_no::BIGINT * 4294967296)<$3
         ORDER BY rank DESC LIMIT 1",
    )
    .bind(book)
    .bind(ids)
    .bind(right.unwrap_or(ceiling))
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    let current: Vec<_> = members.iter().map(|(_, rank)| *rank).collect();
    let next = group_destination_keys(left, right, ceiling, &current).map_err(map_rank_error)?;
    Ok(members
        .into_iter()
        .zip(next)
        .map(
            |((chapter_id, current_key), next_key)| ChapterDisplayRankChange {
                chapter_id,
                current_key,
                next_key,
            },
        )
        .collect())
}

async fn undo_plan(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    revision: i64,
) -> Result<Vec<ChapterDisplayRankChange>, AuthorError> {
    let audit: Vec<(i64, i64, i64)> = sqlx::query_as(
        "SELECT chapter_id,new_key,old_key FROM book_chapter_display_order_audit
         WHERE book_id=$1 AND revision=$2 AND undo_of_revision IS NULL
         ORDER BY chapter_id LIMIT 101",
    )
    .bind(book)
    .bind(revision)
    .fetch_all(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if !(1..=MAX_MOVE_GROUP).contains(&audit.len()) {
        return Err(AuthorError::Conflict);
    }
    let ids: Vec<_> = audit.iter().map(|row| row.0).collect();
    let current = selected_ranks(tx, book, &ids).await?;
    if audit
        .iter()
        .any(|&(id, rank, _)| !current.contains(&(id, rank)))
    {
        return Err(AuthorError::Conflict);
    }
    let restore: Vec<_> = audit.iter().map(|row| row.2).collect();
    let occupied = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM chapters WHERE book_id=$1
           AND COALESCE(display_order_key,chapter_no::BIGINT * 4294967296)=ANY($2))",
    )
    .bind(book)
    .bind(&restore[..])
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if occupied {
        return Err(AuthorError::Conflict);
    }
    Ok(audit
        .into_iter()
        .map(
            |(chapter_id, current_key, next_key)| ChapterDisplayRankChange {
                chapter_id,
                current_key,
                next_key,
            },
        )
        .collect())
}

async fn plan(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    revision: i64,
    command: &ChapterDisplayGroupCommand,
) -> Result<Vec<ChapterDisplayRankChange>, AuthorError> {
    match command {
        ChapterDisplayGroupCommand::Move {
            chapter_ids,
            before_chapter_id,
        } => move_plan(tx, book, chapter_ids, *before_chapter_id).await,
        ChapterDisplayGroupCommand::UndoLatest => undo_plan(tx, book, revision).await,
    }
}

/// Only book-owned, presentation metadata; not chapter or purchase content.
pub struct ChapterOrderHistoryEntry {
    pub revision: i64,
    pub undo_of_revision: Option<i64>,
    pub chapter_count: i64,
    pub chapter_numbers: Vec<i32>,
}

impl PgAuthoring {
    pub async fn owned_chapter_order_history(
        &self,
        actor: i64,
        book: i64,
    ) -> Result<Vec<ChapterOrderHistoryEntry>, AuthorError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        owner_revision(&mut tx, actor, book, false).await?;
        let rows: Vec<(i64, Option<i64>, i64, Vec<i32>)> = sqlx::query_as(
            "WITH latest AS (
                 SELECT DISTINCT revision FROM book_chapter_display_order_audit
                 WHERE book_id=$1 ORDER BY revision DESC LIMIT 10
             )
             SELECT a.revision,min(a.undo_of_revision),count(*),
                    COALESCE(array_agg(c.chapter_no ORDER BY c.chapter_no)
                    FILTER (WHERE c.chapter_no IS NOT NULL),ARRAY[]::INT[])
             FROM latest JOIN book_chapter_display_order_audit a
               ON a.book_id=$1 AND a.revision=latest.revision
             LEFT JOIN chapters c ON c.book_id=a.book_id AND c.id=a.chapter_id
             GROUP BY a.revision ORDER BY a.revision DESC",
        )
        .bind(book)
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(rows
            .into_iter()
            .map(
                |(revision, undo_of_revision, chapter_count, chapter_numbers)| {
                    ChapterOrderHistoryEntry {
                        revision,
                        undo_of_revision,
                        chapter_count,
                        chapter_numbers,
                    }
                },
            )
            .collect())
    }

    pub async fn preview_owned_chapter_display_group(
        &self,
        actor: i64,
        book: i64,
        command: ChapterDisplayGroupCommand,
    ) -> Result<ChapterDisplayGroupPreview, AuthorError> {
        if actor <= 0 || book <= 0 {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let revision = owner_revision(&mut tx, actor, book, false).await?;
        let changes = plan(&mut tx, book, revision, &command).await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(ChapterDisplayGroupPreview {
            book_id: book,
            revision,
            command,
            changes,
        })
    }

    pub async fn apply_owned_chapter_display_group(
        &self,
        actor: i64,
        digest: &[u8; 32],
        expected: ChapterDisplayGroupPreview,
    ) -> Result<i64, AuthorError> {
        let book = expected.book_id;
        if actor <= 0 || book <= 0 || expected.revision < 0 {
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
        let revision = owner_revision(&mut tx, actor, book, true).await?;
        if expected.revision != revision {
            return Err(AuthorError::Conflict);
        }
        let changes = plan(&mut tx, book, revision, &expected.command).await?;
        if changes != expected.changes {
            return Err(AuthorError::Conflict);
        }
        if changes
            .iter()
            .all(|change| change.current_key == change.next_key)
        {
            tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
            return Ok(revision);
        }

        let (before, undo_of) = match expected.command {
            ChapterDisplayGroupCommand::Move {
                before_chapter_id, ..
            } => (before_chapter_id, None),
            ChapterDisplayGroupCommand::UndoLatest => (None, Some(revision)),
        };
        let ids: Vec<_> = changes.iter().map(|row| row.chapter_id).collect();
        let old_keys: Vec<_> = changes.iter().map(|row| row.current_key).collect();
        let new_keys: Vec<_> = changes.iter().map(|row| row.next_key).collect();
        let new_revision = sqlx::query_scalar::<_, i64>(
            "UPDATE books SET chapter_display_order_revision=chapter_display_order_revision+1
             WHERE id=$1 AND chapter_display_order_revision=$2 RETURNING chapter_display_order_revision",
        )
        .bind(book)
        .bind(revision)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Conflict)?;
        let row_count = sqlx::query(
            "WITH affected AS (
                 UPDATE chapters c SET display_order_key=planned.new_key
                 FROM unnest($2::BIGINT[],$3::BIGINT[],$4::BIGINT[])
                      AS planned(id,old_key,new_key)
                 WHERE c.book_id=$1 AND c.id=planned.id AND NOT c.is_deleted AND NOT c.admin_hold
                   AND c.author_draft_archived_at IS NULL
                   AND COALESCE(c.display_order_key,c.chapter_no::BIGINT * 4294967296)=planned.old_key
                 RETURNING c.id,planned.old_key,planned.new_key
             )
             INSERT INTO book_chapter_display_order_audit
                (book_id,revision,actor_user_id,chapter_id,before_chapter_id,old_key,new_key,undo_of_revision)
             SELECT $1,$5,$6,id,$7,old_key,new_key,$8 FROM affected",
        )
        .bind(book)
        .bind(&ids[..])
        .bind(&old_keys[..])
        .bind(&new_keys[..])
        .bind(new_revision)
        .bind(actor)
        .bind(before)
        .bind(undo_of)
        .execute(&mut *tx)
        .await
        .map_err(|error| match error {
            sqlx::Error::Database(ref db) if db.code().as_deref() == Some("23505") => {
                AuthorError::Conflict
            }
            _ => AuthorError::Unavailable,
        })?
        .rows_affected();
        if row_count != changes.len() as u64 {
            return Err(AuthorError::Conflict);
        }
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(new_revision)
    }
}
