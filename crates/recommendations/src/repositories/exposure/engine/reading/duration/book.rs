//! A single participant-authorized book; never the site-wide aggregate.
use super::{counts, DurationItem, ExposureError, PgFlowEngine};
use sqlx::Row;

pub struct BookReadingReport {
    pub book: DurationItem,
    pub chapters: Vec<DurationItem>,
    pub more: bool,
    pub pending: bool,
}

impl PgFlowEngine {
    /// Membership and live login are checked inside the same read snapshot.
    /// No public recommendation classification is needed for an owned book.
    pub async fn book_reading_report(
        &self,
        actor: i64,
        login: &[u8; 32],
        book: i64,
        days: i32,
        after: i64,
    ) -> Result<Option<BookReadingReport>, ExposureError> {
        if actor <= 0 || book <= 0 || after < 0 || !matches!(days, 1 | 7 | 30 | 90) {
            return Err(ExposureError::Invalid);
        }
        let mut tx = self
            .pool
            .begin_with(
                "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;
                 SET LOCAL statement_timeout='150ms'; SET LOCAL lock_timeout='25ms';
                 SET LOCAL transaction_timeout='200ms'; SET LOCAL work_mem='2MB';
                 SET LOCAL max_parallel_workers_per_gather=0",
            )
            .await?;
        let until: i64 = sqlx::query_scalar(
            "SELECT floor(extract(epoch FROM transaction_timestamp())/86400)::bigint+1",
        )
        .fetch_one(&mut *tx)
        .await?;
        let row = sqlx::query(
            "SELECT b.id,b.title,p.visible,p.active,p.guest_visible,p.ambiguous,
                    p.previous_visible,p.updated_at,
                    EXISTS(SELECT 1 FROM flow_reading_refresh q
                           WHERE q.book_id=b.id AND q.due_day<$5) AS pending
             FROM books b
             LEFT JOIN flow_reading_period p
                 ON p.book_id=b.id AND p.days=$4 AND p.until_day=$5
             WHERE b.id=$1 AND NOT b.admin_hold AND NOT b.is_deleted
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND EXISTS(SELECT 1 FROM sessions s JOIN users u ON u.id=s.user_id
                   WHERE s.token_hash=$3 AND s.user_id=$2 AND u.account_state='active'
                     AND s.revoked_at IS NULL AND s.expires_at>now())
               AND EXISTS(SELECT 1 FROM book_members m
                   WHERE m.book_id=b.id AND m.user_id=$2 AND m.is_active
                     AND (m.role IN ('translator','moderator')
                       OR (m.role='owner' AND b.owner_user_id=m.user_id)))",
        )
        .bind(book)
        .bind(actor)
        .bind(login.as_slice())
        .bind(days as i16)
        .bind(until)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let report_book = DurationItem {
            id: row.try_get("id")?,
            title: row.try_get("title")?,
            counts: counts(&row)?,
            previous_visible: row.try_get("previous_visible")?,
        };
        let pending = row.try_get("pending")?;
        let rows = sqlx::query(include_str!("book_chapters.sql"))
            .bind(i64::from(days))
            .bind(until)
            .bind(book)
            .bind(after)
            .fetch_all(&mut *tx)
            .await?;
        tx.commit().await?;
        let more = rows.len() > 20;
        let mut chapters = Vec::with_capacity(20);
        for row in rows.iter().take(20) {
            chapters.push(DurationItem {
                id: row.try_get("id")?,
                title: row.try_get("title")?,
                counts: counts(row)?,
                previous_visible: row.try_get("previous_visible")?,
            });
        }
        Ok(Some(BookReadingReport {
            book: report_book,
            chapters,
            more,
            pending,
        }))
    }
}
