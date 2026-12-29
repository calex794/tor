//! Replay the existing authenticated receipts after closure and before
//! the 72-hour sweep. Readers never wait for this projection.
use super::{ExposureError, PgFlowEngine, Postgres, Transaction};
use crate::domain::flow_engine::reading_session::attribution::{Hourly, Path, Session};
use sqlx::Row;

type Tx<'a> = Transaction<'a, Postgres>;

impl PgFlowEngine {
    async fn quality_tx(&self) -> Result<Tx<'_>, ExposureError> {
        Ok(self
            .pool
            .begin_with(
                "BEGIN; SET LOCAL statement_timeout='150ms'; SET LOCAL lock_timeout='25ms';
                 SET LOCAL work_mem='2MB'; SET LOCAL transaction_timeout='200ms';
                 SET LOCAL max_parallel_workers_per_gather=0",
            )
            .await?)
    }

    /// The closed parent is the job and the idempotency fence. Forget and
    /// TTL use the same parent lock. No session key survives in a summary.
    /// Advance the in-memory scan before recovery so a slow parent cannot
    /// monopolize retries. Reset on wrap. Only a commit clears pending.
    pub async fn project_reading_duration(
        &self,
        after: &mut (i64, i64),
    ) -> Result<bool, ExposureError> {
        let mut tx = self.quality_tx().await?;
        let job: Option<(i64, bool, i64, i64)> = sqlx::query_as(
            "SELECT sid,guest,closed_at,floor(extract(epoch FROM now()))::bigint
             FROM public.flow_reading_sessions
             WHERE closed_at IS NOT NULL AND quality_pending AND (closed_at,sid)>($1,$2)
             ORDER BY closed_at,sid LIMIT 1 FOR UPDATE SKIP LOCKED",
        )
        .bind(after.0)
        .bind(after.1)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((sid, guest, closed_at, now)) = job else {
            *after = (0, 0);
            tx.commit().await?;
            return Ok(false);
        };
        *after = (closed_at, sid);
        let close_day = closed_at / 86400;
        let rows = recover(&mut tx, sid).await?;
        let gap = rows.is_none();
        if let Some(rows) = rows.filter(|r| !r.is_empty()) {
            store(&mut tx, rows, guest, now).await?;
        }
        sqlx::query("UPDATE public.flow_reading_sessions SET quality_pending=false WHERE sid=$1")
            .bind(sid)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "UPDATE public.flow_reading_daily
             SET quality_processed=quality_processed+1,quality_gaps=quality_gaps+$2
             WHERE close_day=$1",
        )
        .bind(close_day)
        .bind(i64::from(gap))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Refresh only coalesced book keys, including expirations at midnight.
    /// Use a fresh statement snapshot after acquiring the job locks.
    pub async fn refresh_reading_periods(&self) -> Result<usize, ExposureError> {
        let mut tx = self.quality_tx().await?;
        let now = super::clock(&mut tx).await? / 1000;
        let day = now / 86400;
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT book_id FROM public.flow_reading_refresh WHERE due_day<=$1
             ORDER BY due_day,book_id LIMIT 128 FOR UPDATE SKIP LOCKED",
        )
        .bind(day)
        .fetch_all(&mut *tx)
        .await?;
        if !ids.is_empty() {
            sqlx::query(include_str!("quality/periods.sql"))
                .bind(&ids)
                .bind(day)
                .bind(now)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(ids.len())
    }

    /// A fixed-period snapshot of existing sparse summaries. It never
    /// runs on a report request, reads raw receipts, or scans all books.
    pub async fn refresh_reading_catalog(&self, days: i32) -> Result<(), ExposureError> {
        if !matches!(days, 1 | 7 | 30 | 90) {
            return Err(ExposureError::Invalid);
        }
        let mut tx = self.quality_tx().await?;
        sqlx::query(include_str!("quality/catalog_snapshot.sql"))
            .bind(days as i16)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn prune_reading_duration(&self) -> Result<u64, ExposureError> {
        let mut tx = self.quality_tx().await?;
        let hour = super::clock(&mut tx).await? / 3_600_000;
        let mut count = 0;
        for (grain, cutoff) in [(1_i16, hour - 167), (24, (hour / 24 - 179) * 24)] {
            count += sqlx::query(include_str!("quality/prune.sql"))
                .bind(grain)
                .bind(cutoff)
                .execute(&mut *tx)
                .await?
                .rows_affected();
        }
        tx.commit().await?;
        Ok(count)
    }
}

async fn recover(tx: &mut Tx<'_>, sid: i64) -> Result<Option<Hourly>, ExposureError> {
    let canonical: Vec<(i64, i32, i32)> = sqlx::query_as(
        "SELECT window_slot,foreground,engaged FROM public.flow_reading_time
         WHERE sid=$1 ORDER BY window_slot LIMIT 98",
    )
    .bind(sid)
    .fetch_all(&mut **tx)
    .await?;
    if canonical.is_empty() {
        return Ok(Some(Hourly::new()));
    }
    // A grant's edition is immutable. Never join today's publication.
    // Unknown paths participate as unresolved time, even alongside a known book.
    let receipts = sqlx::query(
        "SELECT g.edition,c.id AS chapter,c.book_id,r.frames
         FROM public.flow_reading_grants g
         JOIN public.flow_reading_receipts r ON r.digest=g.digest
         LEFT JOIN public.chapter_versions v ON v.id=g.edition
         LEFT JOIN public.chapters c ON c.id=v.chapter_id
         WHERE g.sid=$1 ORDER BY g.ordinal LIMIT 1024",
    )
    .bind(sid)
    .fetch_all(&mut **tx)
    .await?;
    let mut session = Session::default();
    for row in receipts {
        let book: Option<i64> = row.try_get("book_id")?;
        let chapter: Option<i64> = row.try_get("chapter")?;
        let edition = row.try_get("edition")?;
        let path = book.zip(chapter).map(|(book, chapter)| Path {
            book,
            chapter,
            edition,
        });
        if session.record(path, row.try_get("frames")?).is_none() {
            return Ok(None);
        }
    }
    Ok(session.finish(&canonical))
}

async fn store(tx: &mut Tx<'_>, rows: Hourly, guest: bool, now: i64) -> Result<(), ExposureError> {
    let mut columns: [Vec<i64>; 8] = std::array::from_fn(|_| Vec::with_capacity(rows.len()));
    for ((hour, path), count) in rows {
        let values = [
            i64::try_from(hour).map_err(|_| ExposureError::Unavailable)?,
            path.book,
            path.chapter,
            path.edition,
            count.visible,
            count.active,
            count.ambiguous,
            count.ambiguous_active,
        ];
        for (column, value) in columns.iter_mut().zip(values) {
            column.push(value);
        }
    }
    let mut query = sqlx::query(include_str!("quality/store.sql"));
    for column in columns {
        query = query.bind(column);
    }
    query.bind(guest).bind(now).execute(&mut **tx).await?;
    Ok(())
}
