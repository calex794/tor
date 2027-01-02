//! H-04/B-02: bounded owner library without a 100-book truncation.
use super::PgAuthoring;
use crate::services::{
    authoring::AuthorError,
    owned_book_list::{OwnedBookListRow, OwnedBooksPage},
};
use sqlx::Row;

const PAGE_SIZE: usize = 30;

// Shared owner-only state and chapter facts for legacy and frozen-order reads.
// Do not expand visibility or count archived/held chapters on the new path.
macro_rules! owner_state {
    () => {
        r#"CASE
                     WHEN b.lifecycle_status='pending_deletion' THEN 'deletion'
                     WHEN b.visibility_status='blocked' THEN 'blocked'
                     WHEN b.visibility_status='pending_moderation' THEN 'moderation'
                     WHEN b.visibility_status='hidden' AND b.registration_requires_review
                          AND b.registration_approval_decision_id IS NULL
                          AND EXISTS (SELECT 1 FROM book_registration_decisions d
                            WHERE d.book_id=b.id AND d.outcome='rejected'
                              AND d.resulting_visibility_revision=b.visibility_status_revision)
                       THEN 'rejected'
                     WHEN b.visibility_status='hidden' THEN 'hidden'
                     WHEN b.visibility_status='active' AND b.visibility='public' THEN 'published'
                     WHEN b.visibility_status='active' AND b.visibility='draft' THEN 'unpublished'
                     ELSE 'unknown'
                   END"#
    };
}
pub(super) use owner_state;
macro_rules! owner_scope {
    () => {
        "b.owner_user_id=$1 AND NOT b.is_deleted AND NOT b.admin_hold"
    };
}
pub(super) use owner_scope;

// Current accountable owner remains visible under the existing owner read
// contract. A collaborator must have an active Book membership; a stale
// owner membership or a Team reading grant cannot create a workspace role.
macro_rules! workspace_role {
    () => {
        "CASE WHEN b.owner_user_id=$1 THEN 'owner'
              ELSE (SELECT m.role FROM book_members m
                    WHERE m.book_id=b.id AND m.user_id=$1 AND m.is_active
                      AND m.role IN ('translator','moderator')) END"
    };
}
pub(super) use workspace_role;

macro_rules! workspace_scope {
    ($roles:literal) => {
        concat!(
            "NOT b.is_deleted AND NOT b.admin_hold AND (",
            workspace_role!(),
            ")=ANY(",
            $roles,
            "::text[])"
        )
    };
}
pub(super) use workspace_scope;
macro_rules! chapter_facts {
    () => {
        r#"SELECT count(*) AS chapter_count,
                        count(*) FILTER (WHERE c.access_level='paid') AS paid_count,
                        max(e.created_at) FILTER (WHERE c.visibility='public'
                          AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
                          AND e.created_at<=now()) AS last_release
                 FROM chapters c
                 LEFT JOIN chapter_first_release_events e ON e.chapter_id=c.id
                 WHERE c.book_id=b.id AND NOT c.is_deleted AND NOT c.admin_hold
                   AND c.author_draft_archived_at IS NULL"#
    };
}
pub(super) use chapter_facts;

impl PgAuthoring {
    /// Account navigation only: a first draft or active collaborator counts,
    /// even before the first chapter. Use the existing owner and member indexes.
    pub async fn has_workspace_books(&self, actor: i64) -> Result<bool, AuthorError> {
        if actor <= 0 {
            return Err(AuthorError::Forbidden);
        }
        sqlx::query_scalar(concat!(
            "SELECT EXISTS(SELECT 1 FROM books b WHERE ",
            owner_scope!(),
            ") OR EXISTS(
                SELECT 1 FROM book_members m JOIN books b ON b.id=m.book_id
                WHERE m.user_id=$1 AND m.is_active
                  AND m.role IN ('translator','moderator')
                  AND NOT b.is_deleted AND NOT b.admin_hold
            )"
        ))
        .bind(actor)
        .fetch_one(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)
    }

    /// Live total of visible owned books, independent of filters or pagination.
    pub async fn count_owned_books(&self, actor: i64) -> Result<i64, AuthorError> {
        if actor <= 0 {
            return Err(AuthorError::Forbidden);
        }
        sqlx::query_scalar(concat!(
            "SELECT count(*) FROM books b WHERE ",
            owner_scope!()
        ))
        .bind(actor)
        .fetch_one(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)
    }

    /// Scope and filter before pagination; aggregate only the bounded page.
    /// First-release events, not metadata edits or scheduled releases, date a book.
    pub async fn list_owned_books_page(
        &self,
        user_id: i64,
        search: Option<&str>,
        filter: Option<&str>,
        before: Option<i64>,
    ) -> Result<OwnedBooksPage, AuthorError> {
        if user_id <= 0 {
            return Err(AuthorError::Forbidden);
        }
        let search = search.unwrap_or("").trim();
        let filter = filter.unwrap_or("all");
        if search.chars().count() > 160
            || search.contains('\0')
            || !matches!(filter, "all" | "moderation" | "unpublished")
            || before.is_some_and(|id| id <= 0)
        {
            return Err(AuthorError::Invalid);
        }
        let sql = concat!(
            "WITH candidates AS (
                 SELECT b.id,b.title,
                   ",
            owner_state!(),
            " AS state
                 FROM books b
                 WHERE ",
            owner_scope!(),
            "
                   AND ($2::text='' OR CASE WHEN $2 ~ '^[0-9]+$' THEN b.id::text=$2
                        ELSE position(lower($2) in lower(b.title))>0 END)
                   AND ($4::bigint IS NULL OR b.id<$4)
             ), page AS MATERIALIZED (
                 SELECT id,title,state FROM candidates
                 WHERE ($3::text='all' OR state=$3)
                 ORDER BY id DESC LIMIT $5
             )
             SELECT b.id,b.title,b.state,c.chapter_count,c.paid_count,
                    to_char(c.last_release AT TIME ZONE 'UTC','DD.MM.YYYY') AS last_release_date
             FROM page b
             CROSS JOIN LATERAL (
                 ",
            chapter_facts!(),
            "
             ) c
             ORDER BY b.id DESC",
        );
        let rows = sqlx::query(sql)
            .bind(user_id)
            .bind(search)
            .bind(filter)
            .bind(before)
            .bind((PAGE_SIZE + 1) as i64)
            .fetch_all(&self.pool)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let more = rows.len() > PAGE_SIZE;
        let books: Vec<OwnedBookListRow> = rows
            .into_iter()
            .take(PAGE_SIZE)
            .map(decode_row)
            .collect::<Result<_, AuthorError>>()?;
        let next = if more {
            books.last().map(|b| b.id)
        } else {
            None
        };
        Ok(OwnedBooksPage {
            books,
            search: search.to_owned(),
            filter: filter.to_owned(),
            before,
            next,
        })
    }
}

pub(super) fn decode_row(r: sqlx::postgres::PgRow) -> Result<OwnedBookListRow, AuthorError> {
    Ok(OwnedBookListRow {
        id: r.try_get("id").map_err(|_| AuthorError::Unavailable)?,
        title: r.try_get("title").map_err(|_| AuthorError::Unavailable)?,
        state: r.try_get("state").map_err(|_| AuthorError::Unavailable)?,
        chapter_count: r
            .try_get("chapter_count")
            .map_err(|_| AuthorError::Unavailable)?,
        paid_count: r
            .try_get("paid_count")
            .map_err(|_| AuthorError::Unavailable)?,
        last_release_date: r
            .try_get("last_release_date")
            .map_err(|_| AuthorError::Unavailable)?,
    })
}
