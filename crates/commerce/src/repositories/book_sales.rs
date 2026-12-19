//! Canonical D postings only. No observation or purchase mutation.
use super::creator_finance::CreatorFinanceError;
use sqlx::{PgPool, Row};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SalesPeriod {
    pub purchases: i64,
    pub gross_minor: i64,
    pub refunds: i64,
    pub refunded_minor: i64,
    pub swaps: i64,
    pub swapped_minor: i64,
    pub net_minor: i64,
    pub platform_net_minor: i64,
    pub creator_net_minor: i64,
    pub recipient_net_minor: Option<i64>,
}

pub struct BookSalesReport {
    pub title: String,
    /// Two equal UTC sale windows; reversals linked to their original sales
    /// through the capture time, not cash flow on reversal date.
    pub current: Option<SalesPeriod>,
    pub previous: Option<SalesPeriod>,
}

#[derive(Clone)]
pub struct PgBookSales {
    pool: PgPool,
}

impl PgBookSales {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// The HTTP caller owes independent current BookRole or administrator
    /// authorization, before reading and before disclosure. No identity,
    /// individual earning, entitlement, or other recipient is returned.
    /// A recipient filter must come from the verified caller, not HTTP input.
    pub async fn report(
        &self,
        book: i64,
        days: i32,
        recipient: Option<i64>,
    ) -> Result<Option<BookSalesReport>, CreatorFinanceError> {
        if book <= 0 || !matches!(days, 1 | 7 | 30 | 90) || recipient.is_some_and(|id| id <= 0) {
            return Err(CreatorFinanceError::Invalid);
        }
        let unavailable = |_| CreatorFinanceError::Unavailable;
        let mut tx = self
            .pool
            .begin_with(
                "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;
                 SET LOCAL statement_timeout='150ms'; SET LOCAL lock_timeout='25ms';
                 SET LOCAL transaction_timeout='200ms'; SET LOCAL work_mem='2MB';
                 SET LOCAL max_parallel_workers_per_gather=0",
            )
            .await
            .map_err(unavailable)?;
        let title: Option<String> = sqlx::query_scalar("SELECT title FROM books WHERE id=$1")
            .bind(book)
            .fetch_optional(&mut *tx)
            .await
            .map_err(unavailable)?;
        let Some(title) = title else {
            return Ok(None);
        };
        let rows = sqlx::query(include_str!("book_sales.sql"))
            .bind(book)
            .bind(days)
            .bind(recipient)
            .fetch_all(&mut *tx)
            .await
            .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        if rows.len() != 2 {
            return Err(CreatorFinanceError::Unavailable);
        }
        let read =
            |row: &sqlx::postgres::PgRow| -> Result<Option<SalesPeriod>, CreatorFinanceError> {
                if !row.try_get::<bool, _>("available").map_err(unavailable)? {
                    return Ok(None);
                }
                let period = SalesPeriod {
                    purchases: row.try_get("purchases").map_err(unavailable)?,
                    gross_minor: row.try_get("gross").map_err(unavailable)?,
                    refunds: row.try_get("refunds").map_err(unavailable)?,
                    refunded_minor: row.try_get("refunded").map_err(unavailable)?,
                    swaps: row.try_get("swaps").map_err(unavailable)?,
                    swapped_minor: row.try_get("swapped").map_err(unavailable)?,
                    net_minor: row.try_get("net").map_err(unavailable)?,
                    platform_net_minor: row.try_get("platform_net").map_err(unavailable)?,
                    creator_net_minor: row.try_get("creator_net").map_err(unavailable)?,
                    recipient_net_minor: row.try_get("recipient_net").map_err(unavailable)?,
                };
                if period.refunds < 0
                    || period.swaps < 0
                    || period.refunded_minor < 0
                    || period.swapped_minor < 0
                    || period.net_minor < 0
                    || period.platform_net_minor < 0
                    || period.creator_net_minor < 0
                    || period
                        .platform_net_minor
                        .checked_add(period.creator_net_minor)
                        != Some(period.net_minor)
                    || period.recipient_net_minor.is_some() != recipient.is_some()
                    || period
                        .recipient_net_minor
                        .is_some_and(|n| n < 0 || n > period.creator_net_minor)
                    || period
                        .refunds
                        .checked_add(period.swaps)
                        .is_none_or(|n| n > period.purchases)
                    || period
                        .gross_minor
                        .checked_sub(period.refunded_minor)
                        .and_then(|n| n.checked_sub(period.swapped_minor))
                        != Some(period.net_minor)
                {
                    return Err(CreatorFinanceError::Unavailable);
                }
                Ok(Some(period))
            };
        Ok(Some(BookSalesReport {
            title,
            current: read(&rows[0])?,
            previous: read(&rows[1])?,
        }))
    }
}
