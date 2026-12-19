//! Derived Layer sales and access-revocation counts; never payout authority.
use super::{CreatorFinanceError, PgBookSales};
use sqlx::{postgres::PgRow, Row};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayerSalesPeriod {
    pub prepaid: i64,
    pub lifetime: i64,
    pub prepaid_minor: i64,
    pub lifetime_minor: i64,
    pub refund_revocations: i64,
    pub chargeback_revocations: i64,
    pub fraud_revocations: i64,
    pub legal_revocations: i64,
}

pub struct LayerSalesReport {
    pub title: String,
    pub current: Option<LayerSalesPeriod>,
    pub previous: Option<LayerSalesPeriod>,
}

fn unavailable(_: sqlx::Error) -> CreatorFinanceError {
    CreatorFinanceError::Unavailable
}

fn read_period(row: &PgRow) -> Result<Option<LayerSalesPeriod>, CreatorFinanceError> {
    if !row.try_get::<bool, _>("available").map_err(unavailable)? {
        return Ok(None);
    }
    Ok(Some(LayerSalesPeriod {
        prepaid: row.try_get("prepaid").map_err(unavailable)?,
        lifetime: row.try_get("lifetime").map_err(unavailable)?,
        prepaid_minor: row.try_get("prepaid_minor").map_err(unavailable)?,
        lifetime_minor: row.try_get("lifetime_minor").map_err(unavailable)?,
        refund_revocations: row.try_get("refund_revocations").map_err(unavailable)?,
        chargeback_revocations: row.try_get("chargeback_revocations").map_err(unavailable)?,
        fraud_revocations: row.try_get("fraud_revocations").map_err(unavailable)?,
        legal_revocations: row.try_get("legal_revocations").map_err(unavailable)?,
    }))
}

impl PgBookSales {
    /// One crash-atomic 256-key step. A separate turn shares FLOW admission.
    pub async fn project_layer_step(&self) -> Result<bool, CreatorFinanceError> {
        let mut tx = self
            .pool
            .begin_with(
                "BEGIN; SET LOCAL statement_timeout='150ms'; SET LOCAL lock_timeout='25ms';
                 SET LOCAL transaction_timeout='200ms'; SET LOCAL work_mem='2MB';
                 SET LOCAL max_parallel_workers_per_gather=0",
            )
            .await
            .map_err(unavailable)?;
        let (phase, after, terms, revocations): (i16, i64, i64, i64) = sqlx::query_as(
            "SELECT phase,after_term,terms_ceiling,revocations_ceiling
             FROM public.flow_layer_sales_state WHERE singleton FOR UPDATE",
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(unavailable)?;
        if phase < 3 {
            let ceiling = match phase {
                1 => terms,
                2 => revocations,
                _ => return Err(CreatorFinanceError::Unavailable),
            };
            let (count, last): (i64, i64) = sqlx::query_as(include_str!("layer_seed.sql"))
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
                "UPDATE public.flow_layer_sales_state SET phase=$1,after_term=$2 WHERE singleton",
            )
            .bind(next_phase)
            .bind(next_after)
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
            tx.commit().await.map_err(unavailable)?;
            return Ok(true);
        }
        let removed: i64 = sqlx::query_scalar(include_str!("layer_project.sql"))
            .fetch_one(&mut *tx)
            .await
            .map_err(unavailable)?;
        if removed == 0 {
            let pending: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM public.flow_layer_sales_pending)")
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

    /// Sitewide or one Layer; caller must prove live administrator authority
    /// before the read and before disclosure. No raw history scan in HTTP.
    pub async fn layer_report(
        &self,
        days: i32,
        layer: Option<i64>,
    ) -> Result<Option<LayerSalesReport>, CreatorFinanceError> {
        if !matches!(days, 1 | 7 | 30 | 90) || layer.is_some_and(|id| id <= 0) {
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
        let title = if let Some(id) = layer {
            let title: Option<String> =
                sqlx::query_scalar("SELECT title FROM public.commerce_layers WHERE id=$1")
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(unavailable)?;
            let Some(title) = title else {
                return Ok(None);
            };
            title
        } else {
            "Все пакеты".into()
        };
        let rows = sqlx::query(include_str!("layer_report.sql"))
            .bind(days)
            .bind(layer.unwrap_or(0))
            .fetch_all(&mut *tx)
            .await
            .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        if rows.len() != 2 {
            return Err(CreatorFinanceError::Unavailable);
        }
        Ok(Some(LayerSalesReport {
            title,
            current: read_period(&rows[0])?,
            previous: read_period(&rows[1])?,
        }))
    }
}
