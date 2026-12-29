//! Closed over one scope and one UTC calendar window. The estimate and
//! frequency are available only for one compatible, sufficiently large cohort.
use super::*;
use crate::domain::reach_sketch::{ReachSketch, DEFAULT_REACH_PRECISION};

pub struct AccountReachReport {
    pub enabled: bool,
    pub until_epoch: i64,
    pub min_accounts: i32,
    pub active_slots: Option<i64>,
    pub days_available: i64,
    pub rendered: i64,
    pub views: i64,
    pub clicks: i64,
    pub accounts: Option<f64>,
    pub covered: Option<i64>,
    pub incompatible: bool,
    pub pending: i64,
    pub lag_seconds: Option<i64>,
    pub bytes: i64,
    pub last_update: Option<i64>,
}

type StoredDay = (i64, i64, Option<Vec<u8>>, i64);
type Daily = (i64, i64, Vec<u8>);

fn estimate(rows: &[Daily], minimum: i32) -> Result<Option<(f64, i64)>, ExposureError> {
    let mut union: Option<ReachSketch> = None;
    let mut covered = 0_i64;
    for (domain, count, bytes) in rows {
        let sketch = ReachSketch::decode(bytes).map_err(|_| ExposureError::Unavailable)?;
        if *count <= 0
            || *domain <= 0
            || sketch.domain() != *domain as u64
            || sketch.precision() != DEFAULT_REACH_PRECISION
        {
            return Err(ExposureError::Unavailable);
        }
        covered = covered
            .checked_add(*count)
            .ok_or(ExposureError::Unavailable)?;
        match &mut union {
            Some(existing) => {
                existing
                    .merge(&sketch)
                    .map_err(|_| ExposureError::Unavailable)?;
            }
            None => union = Some(sketch),
        }
    }
    let Some(union) = union else { return Ok(None) };
    if i32::from(union.occupied_registers()) < minimum.max(2) {
        return Ok(None);
    }
    let unique = union
        .estimate()
        .filter(|n| *n > 0.0)
        .ok_or(ExposureError::Unavailable)?;
    Ok(Some((unique, covered)))
}

impl PgFlowEngine {
    pub async fn account_reach_report(
        &self,
        days: i32,
        book: Option<i64>,
    ) -> Result<AccountReachReport, ExposureError> {
        if !matches!(days, 1 | 7 | 30 | 90) || book.is_some_and(|id| id <= 0) {
            return Err(ExposureError::Invalid);
        }
        let mut tx = self
            .pool
            .begin_with(
                "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;
             SET LOCAL statement_timeout='500ms'; SET LOCAL lock_timeout='50ms'",
            )
            .await?;
        let row = sqlx::query(
            "SELECT (floor(extract(epoch FROM now())/86400)::bigint+1)*86400000 AS until_ms,
             p.keep_days,p.min_accounts,p.valid_from_ms,p.enabled,
             (SELECT sum(pending_receipts)::bigint FROM public.flow_engine_capacity) AS pending,
             (SELECT GREATEST(0,floor(extract(epoch FROM now()))::bigint-issued_ms/1000)
               FROM public.flow_engine_pages WHERE NOT opportunities_applied OR pending_count>0
               ORDER BY issued_ms,digest LIMIT 1) AS lag,
             pg_total_relation_size('public.flow_reach_coverage')
             +pg_total_relation_size('public.flow_reach_sketch') AS bytes
             FROM (VALUES(true)) s(singleton) LEFT JOIN public.flow_reach_policy p USING(singleton)",
        ).fetch_one(&mut *tx).await?;
        let until: i64 = row.try_get("until_ms")?;
        let start = until - i64::from(days) * 86_400_000;
        let keep = row.try_get::<Option<i32>, _>("keep_days")?.unwrap_or(0);
        let floor = row
            .try_get::<Option<i64>, _>("valid_from_ms")?
            .unwrap_or(until);
        let from = start
            .max(floor)
            .max(until - i64::from(keep) * 86_400_000)
            .min(until);
        let threshold = row
            .try_get::<Option<i32>, _>("min_accounts")?
            .unwrap_or(i32::MAX);
        let scope = book.unwrap_or(0);
        let active_slots = if let Some(id) = book {
            let item = sqlx::query(
                "SELECT p.active FROM rec_materializable_books b
                 LEFT JOIN public.flow_reading_period p ON p.book_id=b.id AND p.days=$2
                   AND p.until_day=$3 AND NOT EXISTS(SELECT 1 FROM public.flow_reading_refresh q
                   WHERE q.book_id=b.id AND q.due_day<$3)
                 WHERE b.id=$1",
            )
            .bind(id)
            .bind(days as i16)
            .bind(until / 86_400_000)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(ExposureError::Missing)?;
            item.try_get("active")?
        } else {
            None
        };
        let (rendered, views, clicks): (i64, i64, i64) = sqlx::query_as(
            "SELECT coalesce(sum(rendered),0)::bigint,coalesce(sum(views),0)::bigint,
             coalesce(sum(clicks),0)::bigint FROM public.flow_engine_hourly
             WHERE bucket_ms >= $1 AND bucket_ms < $2 AND ($3::bigint=0 OR book_id=$3)",
        )
        .bind(start)
        .bind(until)
        .bind(scope)
        .fetch_one(&mut *tx)
        .await?;
        let daily: Vec<StoredDay> = sqlx::query_as(
            "SELECT c.domain,c.covered_views,s.bytes,extract(epoch FROM c.updated_at)::bigint
             FROM public.flow_reach_coverage c LEFT JOIN public.flow_reach_sketch s
             USING(day_ms,scope,domain) WHERE c.scope=$1 AND c.day_ms>=$2 AND c.day_ms<$3
             ORDER BY c.day_ms,c.domain LIMIT 91",
        )
        .bind(scope)
        .bind(from)
        .bind(until)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        let last_update = daily.iter().map(|d| d.3).max();
        let data = daily
            .into_iter()
            .map(|(domain, count, bytes, _)| (domain, count, bytes.unwrap_or_default()))
            .collect::<Vec<_>>();
        let result = if data.len() > 90 {
            Err(ExposureError::Unavailable)
        } else {
            estimate(&data, threshold)
        };
        let invalid = result.is_err() || matches!(result, Ok(Some((_, n))) if n>views);
        let measured = result.ok().flatten().filter(|_| !invalid);
        Ok(AccountReachReport {
            until_epoch: until / 1000,
            min_accounts: threshold,
            active_slots,
            enabled: self.reach_enabled()
                && row.try_get::<Option<bool>, _>("enabled")? == Some(true),
            days_available: (until - from) / 86_400_000,
            rendered,
            views,
            clicks,
            accounts: measured.map(|(n, _)| n),
            covered: measured.map(|(_, v)| v),
            incompatible: invalid,
            pending: row.try_get("pending")?,
            lag_seconds: row.try_get("lag")?,
            bytes: row.try_get("bytes")?,
            last_update,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(domain: u64, hashes: &[u64]) -> Daily {
        let mut sketch = ReachSketch::new(8, domain).unwrap();
        for &hash in hashes {
            sketch.insert_hash(hash);
        }
        (domain as i64, hashes.len() as i64, sketch.encode())
    }

    #[test]
    fn union_across_days_is_not_a_sum_and_frequency_uses_covered_views() {
        let a = day(2, &[1, 2, 2, 3]);
        let b = day(2, &[2, 3, 4]);
        let (unique, views) = estimate(&[a, b], 2).unwrap().unwrap();
        assert_eq!(unique.round(), 4.0);
        assert_eq!(views, 7);
        assert_eq!(estimate(&[], 2).unwrap(), None);
        assert_eq!(estimate(&[day(2, &[2, 2, 2])], 2).unwrap(), None);
        assert_eq!(estimate(&[day(2, &[1, 257, 513])], 2).unwrap(), None);
        assert!(estimate(&[day(2, &[1, 2]), day(3, &[1])], 2).is_err());
        assert!(estimate(&[(1, 1, vec![])], 2).is_err());
    }
}
