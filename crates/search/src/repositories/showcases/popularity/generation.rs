//! Bounded complete rank generation, built off the HTTP path.
use super::{PgShowcases, MAX_DAY_CANDIDATES, MAX_PERIOD_SCORE_BATCH};
use crate::domain::SearchError;
use std::time::Duration;

// Explicit limits: abort the whole generation rather than publish a
// deceptively complete rank from the first books in ID order.
const MAX_SCOPES: usize = 4096;
const BUILD_BUDGET: Duration = Duration::from_secs(12);

// This candidate uses the same canonical source as the existing day rank.
// A reader may contribute to BOTH disjoint growth periods. A single
// last_seen alone cannot recover the previous-period membership.
const SCORE_SQL: &str = concat!(
    "WITH pairs AS (
       SELECT c.book_id,c.user_id,MAX(c.completed_at) AS last_seen,
         bool_or(c.completed_at>=to_timestamp(($1::bigint-1209600)::double precision)
             AND c.completed_at<to_timestamp(($1::bigint-604800)::double precision)) AS prior
",
    verified_free_reader_source!(
        "c.completed_at<to_timestamp($1::bigint::double precision)
         AND c.book_id=ANY($2::bigint[])",
        "c.user_id IS DISTINCT FROM valid.owner_user_id"
    ),
    "GROUP BY c.book_id,c.user_id
     )
     SELECT book_id,
       COUNT(*) FILTER (
         WHERE last_seen>=to_timestamp(($1::bigint-86400)::double precision)),
       COUNT(*) FILTER (
         WHERE last_seen>=to_timestamp(($1::bigint-604800)::double precision)),
       COUNT(*) FILTER (
         WHERE last_seen>=to_timestamp(($1::bigint-2592000)::double precision)),
       COUNT(*),COUNT(*) FILTER (WHERE prior)
     FROM pairs GROUP BY book_id ORDER BY book_id"
);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HomeRankPeriod {
    Day,
    Week,
    Month,
    RetainedHistory,
    Rising,
}

impl HomeRankPeriod {
    const ALL: [Self; 5] = [
        Self::Day,
        Self::Week,
        Self::Month,
        Self::RetainedHistory,
        Self::Rising,
    ];

    fn index(self) -> usize {
        match self {
            Self::Day => 0,
            Self::Week => 1,
            Self::Month => 2,
            Self::RetainedHistory => 3,
            Self::Rising => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HomeRankEntry {
    pub book_id: u64,
    pub score: u64,
    // Secondary tie-break for rising only. Zero for popularity.
    pub current_readers: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HomeRankGeneration {
    pub until_epoch: i64,
    pub scanned_books: usize,
    lists: [Vec<HomeRankEntry>; 5],
}

type ScoreRow = (i64, i64, i64, i64, i64, i64);

impl HomeRankGeneration {
    pub fn entries(&self, period: HomeRankPeriod) -> &[HomeRankEntry] {
        &self.lists[period.index()]
    }

    fn new(until_epoch: i64) -> Self {
        Self {
            until_epoch,
            scanned_books: 0,
            lists: std::array::from_fn(|_| Vec::new()),
        }
    }

    fn add(&mut self, ids: &[i64], rows: &[ScoreRow]) -> Result<(), SearchError> {
        if ids.is_empty()
            || ids.len() > MAX_PERIOD_SCORE_BATCH
            || ids[0] <= 0
            || ids.windows(2).any(|p| p[0] >= p[1])
            || self.scanned_books + ids.len() > MAX_SCOPES
            || rows.len() > ids.len()
            || rows.windows(2).any(|p| p[0].0 >= p[1].0)
        {
            return Err(SearchError::Unavailable);
        }
        for &(id, day, week, month, all, prior) in rows {
            if ids.binary_search(&id).is_err()
                || day < 0
                || day > week
                || week > month
                || month > all
                || all <= 0
                || prior < 0
                || prior > month
            {
                return Err(SearchError::Unavailable);
            }
            for (period, score) in HomeRankPeriod::ALL.into_iter().zip([
                day,
                week,
                month,
                all,
                week.saturating_sub(prior),
            ]) {
                if (period == HomeRankPeriod::Rising && (week < 3 || score <= 0))
                    || (period != HomeRankPeriod::Rising && score < 3)
                {
                    continue;
                }
                self.lists[period.index()].push(HomeRankEntry {
                    book_id: id as u64,
                    score: score as u64,
                    current_readers: if period == HomeRankPeriod::Rising {
                        week as u64
                    } else {
                        0
                    },
                });
            }
        }
        // Keep only the best 512 from each complete prefix. No daily
        // top-list union, and no per-book history or identity in the cache.
        for list in &mut self.lists {
            list.sort_unstable_by(|a, b| {
                (b.score, b.current_readers, b.book_id).cmp(&(
                    a.score,
                    a.current_readers,
                    a.book_id,
                ))
            });
            list.truncate(MAX_DAY_CANDIDATES as usize);
        }
        self.scanned_books += ids.len();
        Ok(())
    }
}

impl PgShowcases {
    /// Explicit background builder only. One read-only repeatable-read
    /// generation, all candidate books or no result. Callers must not use
    /// this as a request fallback. Current production day path is unchanged.
    pub async fn build_home_rank_generation(&self) -> Result<HomeRankGeneration, SearchError> {
        if self.session_digest.is_some() {
            return Err(SearchError::Invalid);
        }
        tokio::time::timeout(BUILD_BUDGET, self.build_home_rank_inner())
            .await
            .map_err(|_| SearchError::Unavailable)?
    }

    async fn build_home_rank_inner(&self) -> Result<HomeRankGeneration, SearchError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| SearchError::Unavailable)?;
        for statement in [
            "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY",
            "SET LOCAL statement_timeout='1500ms'",
            "SET LOCAL lock_timeout='75ms'",
            "SET LOCAL work_mem='4MB'",
        ] {
            sqlx::query(sqlx::AssertSqlSafe(statement))
                .execute(&mut *tx)
                .await
                .map_err(|_| SearchError::Unavailable)?;
        }
        let until: i64 =
            sqlx::query_scalar("SELECT floor(extract(epoch FROM now())/3600)::bigint*3600")
                .fetch_one(&mut *tx)
                .await
                .map_err(|_| SearchError::Unavailable)?;
        if until < 2_592_000 {
            return Err(SearchError::Unavailable);
        }
        let mut generation = HomeRankGeneration::new(until);
        let mut after = 0_i64;
        loop {
            // Ordered existing book-period index. Include even candidates
            // whose facts later fail proof/ACL; omission would bias the rank.
            let ids: Vec<i64> = sqlx::query_scalar(
                "SELECT DISTINCT c.book_id FROM reader_chapter_completions c
                 WHERE c.book_id>$1 AND c.completed_at<to_timestamp($2::double precision)
                 ORDER BY c.book_id LIMIT $3",
            )
            .bind(after)
            .bind(until)
            .bind(MAX_PERIOD_SCORE_BATCH as i64)
            .fetch_all(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
            if ids.is_empty() {
                break;
            }
            if generation.scanned_books + ids.len() > MAX_SCOPES {
                return Err(SearchError::Unavailable);
            }
            let rows: Vec<ScoreRow> = sqlx::query_as(SCORE_SQL)
                .bind(until)
                .bind(&ids)
                .fetch_all(&mut *tx)
                .await
                .map_err(|_| SearchError::Unavailable)?;
            generation.add(&ids, &rows)?;
            after = *ids.last().ok_or(SearchError::Unavailable)?;
        }
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        Ok(generation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_top_is_bounded_and_independent_of_batch_order() {
        let mut generation = HomeRankGeneration::new(3_600_000);
        for start in (1_i64..=640).step_by(64) {
            let ids = (start..start + 64).collect::<Vec<_>>();
            let rows = ids
                .iter()
                .map(|&id| (id, id, id, id, id, 0))
                .collect::<Vec<_>>();
            generation.add(&ids, &rows).unwrap();
        }
        for period in HomeRankPeriod::ALL {
            let entries = generation.entries(period);
            assert_eq!(entries.len(), 512);
            assert_eq!(entries[0].book_id, 640);
            assert_eq!(entries[511].book_id, 129);
        }
    }

    #[test]
    fn minimum_signal_and_rising_tie_break_are_separate() {
        let mut generation = HomeRankGeneration::new(3_600_000);
        generation
            .add(
                &[1, 2, 3, 4],
                &[
                    (1, 2, 5, 6, 9, 2),
                    (2, 3, 6, 6, 9, 3),
                    (3, 1, 2, 2, 2, 0),
                    (4, 3, 3, 5, 8, 4),
                ],
            )
            .unwrap();
        let day = generation.entries(HomeRankPeriod::Day);
        assert_eq!(
            day.iter().map(|r| r.book_id).collect::<Vec<_>>(),
            vec![4, 2]
        );
        let rising = generation.entries(HomeRankPeriod::Rising);
        assert_eq!(
            rising.iter().map(|r| r.book_id).collect::<Vec<_>>(),
            vec![2, 1]
        );
    }

    #[test]
    fn over_capacity_and_invalid_input_fail_closed() {
        let mut generation = HomeRankGeneration::new(3_600_000);
        generation.scanned_books = MAX_SCOPES;
        assert!(generation.add(&[1], &[(1, 3, 3, 3, 3, 0)]).is_err());
        let mut generation = HomeRankGeneration::new(3_600_000);
        assert!(generation.add(&[1], &[(1, 4, 3, 3, 3, 0)]).is_err());
        assert!(generation.add(&[1], &[(2, 3, 3, 3, 3, 0)]).is_err());
    }
}
