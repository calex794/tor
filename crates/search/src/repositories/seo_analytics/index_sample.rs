//! Bounded candidate sampling from the exact live active chapter map.
use super::super::{seo_chapter_evidence::active_verified_from, PgSearch, SearchError};
use crate::domain::{seo_analytics::MAX_INSPECTION_SAMPLE, seo_urls::ChapterUrl};
use std::collections::BTreeSet;

const MAX_ID: u64 = 100_000_000;

// Three rotating bands, and a fourth near the newest numeric identities.
// This is an operational sample, not a population estimator.
fn windows(high: u64, seed: u64) -> [(u64, u64, bool); 4] {
    let width = high.div_ceil(4).max(1);
    let mut result = [(1, 1, false); 4];
    for (i, slot) in result.iter_mut().enumerate().take(3) {
        let start = (i as u64 * width + 1).min(high);
        let end = ((i as u64 + 1) * width).min(high);
        let span = end.saturating_sub(start) + 1;
        let anchor = start + seed.wrapping_mul(2654435761).wrapping_add(i as u64 * 7919) % span;
        *slot = (anchor, end, false);
    }
    result[3] = ((3 * width + 1).min(high), high, true);
    result
}

impl PgSearch {
    pub async fn seo_inspection_sample(
        &self,
        generation: i64,
        seed: u64,
    ) -> Result<Vec<ChapterUrl>, SearchError> {
        if self.viewer_digest.is_some() || generation <= 0 {
            return Err(SearchError::Invalid);
        }
        let high = self.seo_evidence_high_water().await?;
        if high == 0 {
            return Ok(Vec::new());
        }
        if high > MAX_ID {
            return Err(SearchError::Unavailable);
        }
        let mut ids = BTreeSet::new();
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| SearchError::Unavailable)?;
        super::limits(&mut tx, true)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        sqlx::query("SET LOCAL jit=off")
            .execute(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        for (start, end, newest) in windows(high, seed) {
            let order = if newest { "DESC" } else { "ASC" };
            let sql = format!(
                "WITH scanned AS MATERIALIZED (
                     SELECT chapter_id FROM seo_chapter_delivery_evidence
                     WHERE render_generation=$1 AND chapter_id BETWEEN $2 AND $3
                     ORDER BY chapter_id {order} LIMIT 32
                 )
                 SELECT c.id {} AND c.id IN (SELECT chapter_id FROM scanned)
                 ORDER BY c.id {order} LIMIT 3",
                active_verified_from("$1")
            );
            let rows: Vec<i64> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
                .bind(generation)
                .bind(start as i64)
                .bind(end as i64)
                .fetch_all(&mut *tx)
                .await
                .map_err(|_| SearchError::Unavailable)?;
            for id in rows {
                ids.insert(u64::try_from(id).map_err(|_| SearchError::Unavailable)?);
            }
        }
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        if ids.len() > MAX_INSPECTION_SAMPLE as usize {
            return Err(SearchError::Unavailable);
        }
        ids.into_iter()
            .map(|id| ChapterUrl::from_id(id).ok_or(SearchError::Unavailable))
            .collect()
    }

    /// Final active-generation/live-proof check immediately before each
    /// outbound inspection. Never submit the body, metadata or a private URL.
    pub async fn seo_inspection_current(
        &self,
        generation: i64,
        chapter: ChapterUrl,
    ) -> Result<bool, SearchError> {
        if self.viewer_digest.is_some() || generation <= 0 || chapter.id() > MAX_ID {
            return Err(SearchError::Invalid);
        }
        let sql = format!(
            "SELECT EXISTS(SELECT 1 {} AND c.id=$2)",
            active_verified_from("$1")
        );
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| SearchError::Unavailable)?;
        super::limits(&mut tx, true)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        let found = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .bind(generation)
            .bind(chapter.id() as i64)
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_are_bounded_and_rotate() {
        for high in [1, 2, 3, 4, 50, 100_000_000] {
            for (start, end, _) in windows(high, 42) {
                assert!(1 <= start && start <= end && end <= high);
            }
        }
        assert_ne!(windows(200_000, 42), windows(200_000, 43));
        assert_eq!(windows(200_000, 42)[3], windows(200_000, 43)[3]);
    }
}
