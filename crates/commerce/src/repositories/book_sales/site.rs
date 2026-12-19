//! Derived site totals. Financial records remain owned by canonical D.
use super::{read_period, BookSalesReport, CreatorFinanceError, PgBookSales};

fn unavailable(_: sqlx::Error) -> CreatorFinanceError {
    CreatorFinanceError::Unavailable
}

impl PgBookSales {
    /// One crash-atomic bounded backfill or projection step. No caller may
    /// derive entitlements, payouts or accounting decisions from this table.
    pub async fn project_site_step(&self) -> Result<bool, CreatorFinanceError> {
        let mut tx = self
            .pool
            .begin_with(
                "BEGIN; SET LOCAL statement_timeout='150ms'; SET LOCAL lock_timeout='25ms';
                 SET LOCAL transaction_timeout='200ms'; SET LOCAL work_mem='2MB';
                 SET LOCAL max_parallel_workers_per_gather=0",
            )
            .await
            .map_err(unavailable)?;
        let (phase, after, sales, refunds, swaps): (i16, i64, i64, i64, i64) =
            sqlx::query_as(
                "SELECT phase,after_purchase,sales_ceiling,refunds_ceiling,swaps_ceiling
                 FROM public.flow_commerce_state WHERE singleton FOR UPDATE",
            )
            .fetch_one(&mut *tx)
            .await
            .map_err(unavailable)?;
        if phase < 4 {
            let ceiling = match phase {
                1 => sales,
                2 => refunds,
                3 => swaps,
                _ => return Err(CreatorFinanceError::Unavailable),
            };
            let (count, last): (i64, i64) = sqlx::query_as(include_str!("site_seed.sql"))
                .bind(phase)
                .bind(after)
                .bind(ceiling)
                .fetch_one(&mut *tx)
                .await
                .map_err(unavailable)?;
            let (next_phase, next_after) = if count == 256 {
                (phase, last)
            } else {
                (phase + 1, 0)
            };
            sqlx::query(
                "UPDATE public.flow_commerce_state SET phase=$1,after_purchase=$2 WHERE singleton",
            )
            .bind(next_phase)
            .bind(next_after)
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
            tx.commit().await.map_err(unavailable)?;
            return Ok(true);
        }
        let removed: i64 = sqlx::query_scalar(include_str!("site_project.sql"))
            .fetch_one(&mut *tx)
            .await
            .map_err(unavailable)?;
        if removed == 0 {
            let pending: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM public.flow_commerce_pending)")
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(unavailable)?;
            if pending {
                return Err(CreatorFinanceError::Unavailable);
            }
        }
        tx.commit().await.map_err(unavailable)?;
        Ok(removed != 0)
    }

    /// The caller must independently verify a live administrator, before
    /// the read and before disclosure. No raw financial table is read here.
    pub async fn site_report(&self, days: i32) -> Result<BookSalesReport, CreatorFinanceError> {
        if !matches!(days, 1 | 7 | 30 | 90) {
            return Err(CreatorFinanceError::Invalid);
        }
        let mut tx = self
            .pool
            .begin_with(
                "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;
                 SET LOCAL statement_timeout='100ms'; SET LOCAL lock_timeout='25ms';
                 SET LOCAL transaction_timeout='150ms'; SET LOCAL work_mem='2MB';
                 SET LOCAL max_parallel_workers_per_gather=0",
            )
            .await
            .map_err(unavailable)?;
        let rows = sqlx::query(include_str!("site_report.sql"))
            .bind(days)
            .fetch_all(&mut *tx)
            .await
            .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        if rows.len() != 2 {
            return Err(CreatorFinanceError::Unavailable);
        }
        Ok(BookSalesReport {
            title: "Весь сайт".into(),
            current: read_period(&rows[0], None)?,
            previous: read_period(&rows[1], None)?,
        })
    }
}
