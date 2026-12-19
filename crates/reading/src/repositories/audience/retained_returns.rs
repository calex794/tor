//! Matured cohorts of retained, verified chapter completions; no visit linkage.
use super::{unavailable, AudienceError, PgAudience, ReportTimeout};
use crate::services::audience::{book_evidence::BOOK_EVIDENCE_LIMIT, validate_period};
use sqlx::Row;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CompletionCohortCounts {
    pub enrolled_pairs: i64,
    pub returned_pairs: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompletionCohort {
    pub book_id: i64,
    pub horizon: i32,
    /// Inclusive/exclusive UTC cohort days, already mature for this horizon.
    pub from_day: String,
    pub until_day: String,
    /// None for ineligible books, incomplete retained proofs or empty cohort.
    /// A zero numerator only means no verified new chapter completion was found.
    pub counts: Option<CompletionCohortCounts>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompletionReturnReport {
    pub days: i32,
    pub closed_before_day: String,
    pub cohorts: Vec<CompletionCohort>,
}

impl PgAudience {
    /// Explicit diagnostic for an independently authorized administrator.
    /// No identity or individual activity history leaves PostgreSQL. No writes
    /// and no assertion that retained first completion equals first-ever reading.
    pub async fn same_book_completion_returns(
        &self,
        days: i32,
        book_ids: &[i64],
    ) -> Result<CompletionReturnReport, AudienceError> {
        self.completion_returns(days, book_ids, false).await
    }

    /// Internal bounded aggregate input for the shared recommendation
    /// refresh. Identical proof and mature-cohort semantics, much smaller
    /// execution budget; failure means neutral ranking, never retry inline.
    pub async fn ranking_completion_returns(
        &self,
        book_ids: &[i64],
    ) -> Result<CompletionReturnReport, AudienceError> {
        if book_ids.len() > 20 {
            return Err(AudienceError::Invalid);
        }
        self.completion_returns(30, book_ids, true).await
    }

    async fn completion_returns(
        &self,
        days: i32,
        book_ids: &[i64],
        ranking: bool,
    ) -> Result<CompletionReturnReport, AudienceError> {
        validate_period(days)?;
        if book_ids.is_empty()
            || book_ids.len() > BOOK_EVIDENCE_LIMIT
            || book_ids.iter().any(|id| *id <= 0)
        {
            return Err(AudienceError::Invalid);
        }
        let mut ids = book_ids.to_vec();
        ids.sort_unstable();
        ids.dedup();
        let mut tx = if ranking {
            self.pool
                .begin_with(
                    "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;
                     SET LOCAL statement_timeout='100ms'; SET LOCAL lock_timeout='25ms';
                     SET LOCAL transaction_timeout='120ms'; SET LOCAL work_mem='2MB';
                     SET LOCAL max_parallel_workers_per_gather=0",
                )
                .await
                .map_err(unavailable)?
        } else {
            self.begin_report(ReportTimeout::StatementAndLock).await?
        };
        let rows = sqlx::query(include_str!("retained_returns.sql"))
            .bind(days)
            .bind(&ids)
            .fetch_all(&mut *tx)
            .await
            .map_err(unavailable)?;
        if rows.len() != 2 * ids.len() {
            return Err(AudienceError::Unavailable);
        }
        let closed_before_day: String =
            rows[0].try_get("closed_before_day").map_err(unavailable)?;
        let mut cohorts = Vec::with_capacity(rows.len());
        for (index, row) in rows.iter().enumerate() {
            let book_id: i64 = row.try_get("book_id").map_err(unavailable)?;
            let horizon: i32 = row.try_get("horizon").map_err(unavailable)?;
            let enrolled: i64 = row.try_get("enrolled").map_err(unavailable)?;
            let returned: i64 = row.try_get("returned").map_err(unavailable)?;
            let eligible: bool = row.try_get("eligible").map_err(unavailable)?;
            let incomplete: bool = row.try_get("incomplete").map_err(unavailable)?;
            let closed: String = row.try_get("closed_before_day").map_err(unavailable)?;
            if book_id != ids[index / 2]
                || horizon != [7, 30][index % 2]
                || enrolled < 0
                || returned < 0
                || returned > enrolled
                || closed != closed_before_day
            {
                return Err(AudienceError::Unavailable);
            }
            cohorts.push(CompletionCohort {
                book_id,
                horizon,
                from_day: row.try_get("from_day").map_err(unavailable)?,
                until_day: row.try_get("until_day").map_err(unavailable)?,
                counts: (eligible && !incomplete && enrolled > 0).then_some(
                    CompletionCohortCounts {
                        enrolled_pairs: enrolled,
                        returned_pairs: returned,
                    },
                ),
            });
        }
        tx.commit().await.map_err(unavailable)?;
        Ok(CompletionReturnReport {
            days,
            closed_before_day,
            cohorts,
        })
    }
}
