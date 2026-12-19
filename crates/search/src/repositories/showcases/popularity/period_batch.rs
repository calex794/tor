//! HOME-RANK-02A: bounded, refresh-only exact score candidate.
//! No request path, identity table or globally consistent generation is
//! introduced here. The caller must handle cross-batch invalidation.
use super::{PERIOD_POPULARITY_LAST_SEEN_SQL, PgShowcases};
use crate::domain::SearchError;
use std::time::Duration;

pub const MAX_PERIOD_SCORE_BATCH: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeriodScore {
    pub book_id: u64,
    pub day: u64,
    pub week: u64,
    pub month: u64,
    pub retained_history: u64,
}

impl PgShowcases {
    /// Compute scores for a bounded, strictly increasing list of internal
    /// book IDs using a common exclusive UTC hour watermark. Results contain
    /// no account IDs. Books with no qualifying facts have no output row.
    ///
    /// This is a background-build candidate only, not a visibility grant.
    /// No hot-path fallback may call it. A historical watermark describes
    /// completion time, not historical ACL or account state.
    pub async fn period_scores_for_refresh(
        &self,
        book_ids: &[u64],
        until_epoch: i64,
    ) -> Result<Vec<PeriodScore>, SearchError> {
        if self.session_digest.is_some()
            || book_ids.is_empty()
            || book_ids.len() > MAX_PERIOD_SCORE_BATCH
            || book_ids[0] == 0
            || book_ids.windows(2).any(|p| p[0] >= p[1])
            || until_epoch < 2_592_000
            || until_epoch % 3600 != 0
        {
            return Err(SearchError::Invalid);
        }
        let ids = book_ids
            .iter()
            .map(|&id| i64::try_from(id).map_err(|_| SearchError::Invalid))
            .collect::<Result<Vec<_>, _>>()?;
        tokio::time::timeout(
            Duration::from_secs(2),
            self.period_scores_inner(&ids, until_epoch),
        )
        .await
        .map_err(|_| SearchError::Unavailable)?
    }

    async fn period_scores_inner(
        &self,
        ids: &[i64],
        until_epoch: i64,
    ) -> Result<Vec<PeriodScore>, SearchError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| SearchError::Unavailable)?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        sqlx::query("SET LOCAL statement_timeout='1500ms'")
            .execute(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        sqlx::query("SET LOCAL lock_timeout='75ms'")
            .execute(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        let current_hour: i64 =
            sqlx::query_scalar("SELECT floor(extract(epoch FROM now())/3600)::bigint*3600")
                .fetch_one(&mut *tx)
                .await
                .map_err(|_| SearchError::Unavailable)?;
        if until_epoch > current_hour {
            return Err(SearchError::Invalid);
        }
        let raw: Vec<(i64, i64, i64, i64, i64)> =
            sqlx::query_as(PERIOD_POPULARITY_LAST_SEEN_SQL)
                .bind(until_epoch)
                .bind(ids)
                .fetch_all(&mut *tx)
                .await
                .map_err(|_| SearchError::Unavailable)?;
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;

        if raw.len() > ids.len()
            || raw.windows(2).any(|p| p[0].0 >= p[1].0)
            || raw.iter().any(|&(id, day, week, month, all)| {
                ids.binary_search(&id).is_err()
                    || day < 0
                    || day > week
                    || week > month
                    || month > all
                    || all <= 0
            })
        {
            return Err(SearchError::Unavailable);
        }
        raw.into_iter()
            .map(|(id, day, week, month, all)| {
                Ok(PeriodScore {
                    book_id: u64::try_from(id).map_err(|_| SearchError::Unavailable)?,
                    day: u64::try_from(day).map_err(|_| SearchError::Unavailable)?,
                    week: u64::try_from(week).map_err(|_| SearchError::Unavailable)?,
                    month: u64::try_from(month).map_err(|_| SearchError::Unavailable)?,
                    retained_history: u64::try_from(all).map_err(|_| SearchError::Unavailable)?,
                })
            })
            .collect()
    }
}
