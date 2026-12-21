//! Read-only C aggregate for the independently authorized site administrator.
//! Canonical facts remain owned by C; no REC identity, profile or event is created.
mod book_evidence;
mod canonical;
mod closed;
mod continuation;
mod intent;
mod p10;
mod publication_trends;
mod reading_episodes;
mod retained_returns;
mod time;
mod transaction;

use crate::services::audience::{
    validate_period, AudienceCounts, AudienceError, AudiencePeriod, AudienceReport,
};
pub use continuation::{ChapterContinuationCounts, ChapterContinuationReport};
pub use p10::{P10PeriodEstimate, P10ShadowReport, ReachPeriodEstimate, ReachShadowReport};
pub use publication_trends::{PublicationPeriod, PublicationTrends};
pub use reading_episodes::{ReadingEpisodeCounts, ReadingEpisodePeriod, ReadingEpisodeReport};
pub use retained_returns::{CompletionCohort, CompletionCohortCounts, CompletionReturnReport};
use sqlx::{postgres::PgRow, PgPool, Row};
use transaction::ReportTimeout;

#[derive(Clone)]
pub struct PgAudience {
    pool: PgPool,
}

impl PgAudience {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Two adjacent equal intervals share one database snapshot and UTC anchor.
    /// For this report identity is used only inside COUNT(DISTINCT), never returned or persisted.
    pub async fn report(&self, days: i32) -> Result<AudienceReport, AudienceError> {
        validate_period(days)?;
        let mut tx = self.begin_report(ReportTimeout::StatementOnly).await?;
        let rows = sqlx::query(REPORT_SQL)
            .bind(days)
            .fetch_all(&mut *tx)
            .await
            .map_err(unavailable)?;
        if rows.len() != 2 {
            return Err(AudienceError::Unavailable);
        }
        let measured_at_utc = rows[0].try_get("measured_at").map_err(unavailable)?;
        let current = period(&rows[0])?;
        let previous = period(&rows[1])?;
        tx.commit().await.map_err(unavailable)?;
        Ok(AudienceReport {
            days,
            measured_at_utc,
            current,
            previous,
        })
    }
}

fn unavailable(_: sqlx::Error) -> AudienceError {
    AudienceError::Unavailable
}

fn period(row: &PgRow) -> Result<AudiencePeriod, AudienceError> {
    let counts = AudienceCounts {
        starts: row.try_get("starts").map_err(unavailable)?,
        completions: row.try_get("completions").map_err(unavailable)?,
        unique_readers: row.try_get("unique_readers").map_err(unavailable)?,
        unique_started: row.try_get("unique_started").map_err(unavailable)?,
        unique_completed: row.try_get("unique_completed").map_err(unavailable)?,
    };
    Ok(AudiencePeriod {
        from_utc: row.try_get("from_utc").map_err(unavailable)?,
        until_utc: row.try_get("until_utc").map_err(unavailable)?,
        available: true,
        counts: (counts.starts != 0 || counts.completions != 0).then_some(counts),
    })
}

// Only the immutable first C chapter fact plus its matching domain event is
// evidence. An arbitrary outbox payload, HTTP GET or delivery grant is not.
// Current book visibility and later purchase revocation do not rewrite a past
// authorized fact; no title, book ID, account ID, or paid content leaves SQL.
const REPORT_SQL: &str = concat!(
    include_str!("audience/evidence.sql"),
    include_str!("audience/report.sql"),
);
