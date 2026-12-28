//! B-12: resolve canonical numbers and preview actual visible neighbors.
use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChapterGroupNumberSelection {
    Explicit(Vec<i32>),
    Range { first: i32, last: i32 },
    UndoLatest,
}

#[derive(Debug)]
pub struct NumberedRankChange {
    pub number: i32,
    pub previous_before: Option<i32>,
    pub previous_after: Option<i32>,
    pub next_before: Option<i32>,
    pub next_after: Option<i32>,
}

#[derive(Debug)]
pub struct NumberedGroupPreview {
    pub plan: ChapterDisplayGroupPreview,
    pub rows: Vec<NumberedRankChange>,
}

async fn resolve(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    selection: ChapterGroupNumberSelection,
    before: Option<i32>,
) -> Result<ChapterDisplayGroupCommand, AuthorError> {
    let ids: Vec<i64> = match selection {
        ChapterGroupNumberSelection::UndoLatest => {
            if before.is_some() {
                return Err(AuthorError::Invalid);
            }
            return Ok(ChapterDisplayGroupCommand::UndoLatest);
        }
        ChapterGroupNumberSelection::Explicit(mut numbers) => {
            numbers.sort_unstable();
            if !(2..=MAX_MOVE_GROUP).contains(&numbers.len())
                || numbers.iter().any(|&number| number <= 0)
                || numbers.windows(2).any(|pair| pair[0] == pair[1])
            {
                return Err(AuthorError::Invalid);
            }
            let ids: Vec<i64> = sqlx::query_scalar(
                "SELECT id FROM chapters WHERE book_id=$1 AND chapter_no=ANY($2)
                   AND NOT is_deleted AND NOT admin_hold AND author_draft_archived_at IS NULL
                   AND visibility IN ('draft','public')
                 ORDER BY chapter_no FOR SHARE",
            )
            .bind(book)
            .bind(&numbers)
            .fetch_all(&mut **tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
            if ids.len() != numbers.len() {
                return Err(AuthorError::Missing);
            }
            ids
        }
        ChapterGroupNumberSelection::Range { first, last } => {
            if first <= 0 || last < first {
                return Err(AuthorError::Invalid);
            }
            // Range means the existing visible chapters, not all integers
            // between its endpoints. Limit the result before locking rows.
            sqlx::query_scalar(
                "SELECT id FROM chapters WHERE book_id=$1 AND chapter_no BETWEEN $2 AND $3
                   AND NOT is_deleted AND NOT admin_hold AND author_draft_archived_at IS NULL
                   AND visibility IN ('draft','public')
                 ORDER BY chapter_no LIMIT 101 FOR SHARE",
            )
            .bind(book)
            .bind(first)
            .bind(last)
            .fetch_all(&mut **tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?
        }
    };
    if !(2..=MAX_MOVE_GROUP).contains(&ids.len()) || before.is_some_and(|number| number <= 0) {
        return Err(AuthorError::Invalid);
    }
    let before_chapter_id = if let Some(number) = before {
        Some(
            sqlx::query_scalar(
                "SELECT id FROM chapters WHERE book_id=$1 AND chapter_no=$2
                   AND NOT is_deleted AND NOT admin_hold AND author_draft_archived_at IS NULL
                   AND visibility IN ('draft','public')
                 FOR SHARE",
            )
            .bind(book)
            .bind(number)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?
            .ok_or(AuthorError::Missing)?,
        )
    } else {
        None
    };
    Ok(ChapterDisplayGroupCommand::Move {
        chapter_ids: ids,
        before_chapter_id,
    })
}

type NeighborRow = (i32, Option<i32>, Option<i32>, Option<i32>, Option<i32>);

async fn neighbors(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    changes: &[ChapterDisplayRankChange],
) -> Result<Vec<NumberedRankChange>, AuthorError> {
    let ids: Vec<_> = changes.iter().map(|row| row.chapter_id).collect();
    let old: Vec<_> = changes.iter().map(|row| row.current_key).collect();
    let new: Vec<_> = changes.iter().map(|row| row.next_key).collect();
    // Query only the immediate visible non-selected neighbors around each
    // old/new rank. No full Book or chapter bodies are returned to the form.
    let rows: Vec<NeighborRow> = sqlx::query_as(
        "SELECT c.chapter_no,
           (SELECT n.chapter_no FROM chapters n WHERE n.book_id=$1 AND NOT (n.id=ANY($2))
              AND NOT n.is_deleted AND NOT n.admin_hold AND n.visibility IN ('draft','public')
              AND COALESCE(n.display_order_key,n.chapter_no::BIGINT * 4294967296)<p.old_key
              ORDER BY COALESCE(n.display_order_key,n.chapter_no::BIGINT * 4294967296) DESC LIMIT 1),
           (SELECT n.chapter_no FROM chapters n WHERE n.book_id=$1 AND NOT (n.id=ANY($2))
              AND NOT n.is_deleted AND NOT n.admin_hold AND n.visibility IN ('draft','public')
              AND COALESCE(n.display_order_key,n.chapter_no::BIGINT * 4294967296)>p.old_key
              ORDER BY COALESCE(n.display_order_key,n.chapter_no::BIGINT * 4294967296) LIMIT 1),
           (SELECT n.chapter_no FROM chapters n WHERE n.book_id=$1 AND NOT (n.id=ANY($2))
              AND NOT n.is_deleted AND NOT n.admin_hold AND n.visibility IN ('draft','public')
              AND COALESCE(n.display_order_key,n.chapter_no::BIGINT * 4294967296)<p.new_key
              ORDER BY COALESCE(n.display_order_key,n.chapter_no::BIGINT * 4294967296) DESC LIMIT 1),
           (SELECT n.chapter_no FROM chapters n WHERE n.book_id=$1 AND NOT (n.id=ANY($2))
              AND NOT n.is_deleted AND NOT n.admin_hold AND n.visibility IN ('draft','public')
              AND COALESCE(n.display_order_key,n.chapter_no::BIGINT * 4294967296)>p.new_key
              ORDER BY COALESCE(n.display_order_key,n.chapter_no::BIGINT * 4294967296) LIMIT 1)
         FROM unnest($2::BIGINT[],$3::BIGINT[],$4::BIGINT[]) WITH ORDINALITY
              AS p(id,old_key,new_key,ordinal)
         JOIN chapters c ON c.id=p.id AND c.book_id=$1
         ORDER BY p.ordinal",
    )
    .bind(book)
    .bind(&ids)
    .bind(&old)
    .bind(&new)
    .fetch_all(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if rows.len() != changes.len() {
        return Err(AuthorError::Conflict);
    }
    Ok(rows
        .into_iter()
        .map(
            |(number, previous_before, previous_after, next_before, next_after)| {
                NumberedRankChange {
                    number,
                    previous_before,
                    previous_after,
                    next_before,
                    next_after,
                }
            },
        )
        .collect())
}

impl PgAuthoring {
    pub async fn preview_owned_chapter_display_group_by_number(
        &self,
        actor: i64,
        book: i64,
        selection: ChapterGroupNumberSelection,
        before: Option<i32>,
    ) -> Result<NumberedGroupPreview, AuthorError> {
        if actor <= 0 || book <= 0 {
            return Err(AuthorError::Missing);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let revision = owner_revision(&mut tx, actor, book, false).await?;
        let command = resolve(&mut tx, book, selection, before).await?;
        let changes = plan(&mut tx, book, revision, &command).await?;
        let rows = neighbors(&mut tx, book, &changes).await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(NumberedGroupPreview {
            plan: ChapterDisplayGroupPreview {
                book_id: book,
                revision,
                command,
                changes,
            },
            rows,
        })
    }
}
