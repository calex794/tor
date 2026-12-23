//! H-04/B-02: bounded owner library without a 100-book truncation.
use super::PgAuthoring;
use crate::services::authoring::AuthorError;
use sqlx::Row;

const PAGE_SIZE: usize = 30;

#[derive(Debug)]
pub struct OwnedBookListRow {
    pub id: i64,
    pub title: String,
    pub state: String,
    pub chapter_count: i64,
    pub paid_count: i64,
    pub last_release_date: Option<String>,
}

#[derive(Debug, Default)]
pub struct OwnedBooksPage {
    pub books: Vec<OwnedBookListRow>,
    pub search: String,
    pub filter: String,
    pub before: Option<i64>,
    pub next: Option<i64>,
}

impl PgAuthoring {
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
        let rows = sqlx::query(
            "WITH candidates AS (
                 SELECT b.id,b.title,
                   CASE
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
                   END AS state
                 FROM books b
                 WHERE b.owner_user_id=$1 AND NOT b.is_deleted AND NOT b.admin_hold
                   AND ($2::text='' OR CASE WHEN $2 ~ '^[0-9]+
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
                 SELECT count(*) AS chapter_count,
                        count(*) FILTER (WHERE c.access_level='paid') AS paid_count,
                        max(e.created_at) FILTER (WHERE c.visibility='public'
                          AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
                          AND e.created_at<=now()) AS last_release
                 FROM chapters c
                 LEFT JOIN chapter_first_release_events e ON e.chapter_id=c.id
                 WHERE c.book_id=b.id AND NOT c.is_deleted AND NOT c.admin_hold
                   AND c.author_draft_archived_at IS NULL
             ) c
             ORDER BY b.id DESC",
        )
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
            .map(|r| {
                Ok(OwnedBookListRow {
                    id: r.try_get("id").map_err(|_| AuthorError::Unavailable)?,
                    title: r.try_get("title").map_err(|_| AuthorError::Unavailable)?,
                    state: r.try_get("state").map_err(|_| AuthorError::Unavailable)?,
                    chapter_count: r
                        .try_get("chapter_count")
                        .map_err(|_| AuthorError::Unavailable)?,
                    paid_count: r.try_get("paid_count").map_err(|_| AuthorError::Unavailable)?,
                    last_release_date: r
                        .try_get("last_release_date")
                        .map_err(|_| AuthorError::Unavailable)?,
                })
            })
            .collect::<Result<_, AuthorError>>()?;
        let next = if more { books.last().map(|b| b.id) } else { None };
        Ok(OwnedBooksPage {
            books,
            search: search.to_owned(),
            filter: filter.to_owned(),
            before,
            next,
        })
    }
}
 THEN b.id::text=$2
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
                 SELECT count(*) AS chapter_count,
                        count(*) FILTER (WHERE c.access_level='paid') AS paid_count,
                        max(e.created_at) FILTER (WHERE c.visibility='public'
                          AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
                          AND e.created_at<=now()) AS last_release
                 FROM chapters c
                 LEFT JOIN chapter_first_release_events e ON e.chapter_id=c.id
                 WHERE c.book_id=b.id AND NOT c.is_deleted AND NOT c.admin_hold
                   AND c.author_draft_archived_at IS NULL
             ) c
             ORDER BY b.id DESC",
        )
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
            .map(|r| {
                Ok(OwnedBookListRow {
                    id: r.try_get("id").map_err(|_| AuthorError::Unavailable)?,
                    title: r.try_get("title").map_err(|_| AuthorError::Unavailable)?,
                    state: r.try_get("state").map_err(|_| AuthorError::Unavailable)?,
                    chapter_count: r
                        .try_get("chapter_count")
                        .map_err(|_| AuthorError::Unavailable)?,
                    paid_count: r.try_get("paid_count").map_err(|_| AuthorError::Unavailable)?,
                    last_release_date: r
                        .try_get("last_release_date")
                        .map_err(|_| AuthorError::Unavailable)?,
                })
            })
            .collect::<Result<_, AuthorError>>()?;
        let next = if more { books.last().map(|b| b.id) } else { None };
        Ok(OwnedBooksPage {
            books,
            search: search.to_owned(),
            filter: filter.to_owned(),
            before,
            next,
        })
    }
}
