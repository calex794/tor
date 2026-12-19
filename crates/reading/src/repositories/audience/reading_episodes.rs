//! Read-only groups of retained C facts, not website visits or active time.
use super::{unavailable, AudienceError, PgAudience, ReportTimeout};
use crate::services::audience::validate_period;
use sqlx::{postgres::PgRow, Row};
use tor_contracts::flow::VISIT_IDLE_TIMEOUT_SECONDS;

const EPISODES_SQL: &str = concat!(
    include_str!("evidence.sql"),
    include_str!("reading_episodes.sql"),
);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ReadingEpisodeCounts {
    pub facts: i64,
    /// Start after a gap of at least 30 minutes among retained verified facts.
    pub observed_starts: i64,
    pub continued_facts: i64,
    /// First observed fact too close to the earliest scanned boundary.
    pub boundary_unknown: i64,
    /// Strictly ordered completion/start pairs with a public successor.
    pub comparable_pairs: i64,
    pub next_chapter_starts: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReadingEpisodePeriod {
    pub from_utc: String,
    pub until_utc: String,
    /// No retained evidence is not proof of no reading activity.
    pub counts: Option<ReadingEpisodeCounts>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReadingEpisodeReport {
    pub days: i32,
    pub measured_at_utc: String,
    pub current: ReadingEpisodePeriod,
    pub previous: ReadingEpisodePeriod,
}

impl PgAudience {
    /// Explicit admin diagnostic using the same evidence predicate and bounds
    /// as the canonical report. Accounts and timestamps never leave SQL.
    /// No collection, writes, inferred dwell time or individual visit history.
    pub async fn reading_episode_report(
        &self,
        days: i32,
    ) -> Result<ReadingEpisodeReport, AudienceError> {
        validate_period(days)?;
        let mut tx = self.begin_report(ReportTimeout::StatementAndLock).await?;
        let rows = sqlx::query(EPISODES_SQL)
            .bind(days)
            .bind(VISIT_IDLE_TIMEOUT_SECONDS as f64)
            .fetch_all(&mut *tx)
            .await
            .map_err(unavailable)?;
        if rows.len() != 2 {
            return Err(AudienceError::Unavailable);
        }
        let current = period(&rows[0], 0)?;
        let previous = period(&rows[1], 1)?;
        if current.from_utc != previous.until_utc {
            return Err(AudienceError::Unavailable);
        }
        let report = ReadingEpisodeReport {
            days,
            measured_at_utc: rows[0].try_get("measured_at_utc").map_err(unavailable)?,
            current,
            previous,
        };
        tx.commit().await.map_err(unavailable)?;
        Ok(report)
    }
}

fn period(row: &PgRow, ordinal: i32) -> Result<ReadingEpisodePeriod, AudienceError> {
    let counts = ReadingEpisodeCounts {
        facts: row.try_get("facts").map_err(unavailable)?,
        observed_starts: row.try_get("observed_starts").map_err(unavailable)?,
        continued_facts: row.try_get("continued_facts").map_err(unavailable)?,
        boundary_unknown: row.try_get("boundary_unknown").map_err(unavailable)?,
        comparable_pairs: row.try_get("comparable_pairs").map_err(unavailable)?,
        next_chapter_starts: row.try_get("next_chapter_starts").map_err(unavailable)?,
    };
    if row.try_get::<i32, _>("ordinal").map_err(unavailable)? != ordinal
        || [
            counts.facts,
            counts.observed_starts,
            counts.continued_facts,
            counts.boundary_unknown,
            counts.comparable_pairs,
            counts.next_chapter_starts,
        ]
        .iter()
        .any(|&count| count < 0)
        || counts.next_chapter_starts > counts.comparable_pairs
        || counts.comparable_pairs > counts.continued_facts
        || counts
            .observed_starts
            .checked_add(counts.continued_facts)
            .and_then(|total| total.checked_add(counts.boundary_unknown))
            != Some(counts.facts)
    {
        return Err(AudienceError::Unavailable);
    }
    Ok(ReadingEpisodePeriod {
        from_utc: row.try_get("from_utc").map_err(unavailable)?,
        until_utc: row.try_get("until_utc").map_err(unavailable)?,
        counts: (counts.facts > 0).then_some(counts),
    })
}
