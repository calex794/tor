//! Private aggregate over the same visible issue queue, without loading quotes.
use super::{IssueError, PgTextIssues};

#[derive(Debug, PartialEq, Eq)]
pub struct OpenIssueBook {
    pub book_id: i64,
    pub title: String,
    pub count: i64,
}

#[derive(Debug, PartialEq, Eq)]
pub struct OpenIssueSummary {
    pub total: i64,
    pub books: Vec<OpenIssueBook>,
    pub next_before: Option<i64>,
}

impl PgTextIssues {
    /// Exact actor-wide total, with at most five book links per overview page.
    /// No row for an invalid session. The count excludes inaccessible paid
    /// issues exactly like author_page. Cursor only limits links, not total.
    pub async fn open_issue_summary(
        &self,
        actor: i64,
        digest: &[u8; 32],
        before: Option<i64>,
    ) -> Result<Option<OpenIssueSummary>, IssueError> {
        if actor <= 0 || before.is_some_and(|id| id <= 0) {
            return Err(IssueError::Invalid);
        }
        let mut tx = self.pool.begin().await.map_err(|_| IssueError::Unavailable)?;
        sqlx::query("SET LOCAL statement_timeout = '200ms'")
            .execute(&mut *tx).await.map_err(|_| IssueError::Unavailable)?;
        let rows = sqlx::query_as::<_, (i64, Option<i64>, Option<String>, Option<i64>)>(concat!(
            "WITH actor AS MATERIALIZED (
                 SELECT u.id FROM users u JOIN sessions s ON s.user_id=u.id
                 WHERE u.id=$1 AND u.account_state='active'
                   AND s.token_hash=$2 AND s.revoked_at IS NULL AND s.expires_at>now()
             ), grouped AS MATERIALIZED (
                 SELECT i.book_id, count(*)::bigint AS count
                 FROM actor a JOIN book_members scope ON scope.user_id=a.id AND scope.is_active
                 JOIN text_issues i ON i.book_id=scope.book_id
                 JOIN chapters c ON c.id=i.chapter_id AND c.book_id=i.book_id
                 WHERE i.status IN ('new','in_review') AND ",
            visible_author_issue!("a.id"),
            " GROUP BY i.book_id
             ), totals AS (SELECT COALESCE(sum(count),0)::bigint AS total FROM grouped)
             SELECT totals.total, page.book_id, page.title, page.count
             FROM actor CROSS JOIN totals
             LEFT JOIN LATERAL (
                 SELECT g.book_id,b.title,g.count FROM grouped g JOIN books b ON b.id=g.book_id
                 WHERE ($3::bigint IS NULL OR g.book_id<$3)
                 ORDER BY g.book_id DESC LIMIT 6
             ) page ON TRUE
             ORDER BY page.book_id DESC NULLS LAST"
        ))
        .bind(actor).bind(digest.as_slice()).bind(before)
        .fetch_all(&mut *tx).await.map_err(|_| IssueError::Unavailable)?;
        tx.commit().await.map_err(|_| IssueError::Unavailable)?;
        let Some(first) = rows.first() else {
            return Ok(None);
        };
        let total = first.0;
        let mut books = Vec::new();
        for (_, id, title, count) in rows {
            match (id, title, count) {
                (Some(book_id), Some(title), Some(count)) => books.push(OpenIssueBook { book_id, title, count }),
                (None, None, None) => (),
                _ => return Err(IssueError::Unavailable),
            }
        }
        let more = books.len() > 5;
        books.truncate(5);
        let next_before = if more { books.last().map(|b| b.book_id) } else { None };
        Ok(Some(OpenIssueSummary { total, books, next_before }))
    }
}
