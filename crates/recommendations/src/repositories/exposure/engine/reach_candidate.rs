//! One grouped writer for the isolated fixture and installed account reach.
//! The caller owns receipt idempotency, exact counters and rollback.
use super::*;
use crate::domain::{
    flow_engine::audience::{AccountReachProjection, ReachDelta, ReachScope},
    reach_sketch::{ReachSketch, DEFAULT_REACH_PRECISION},
};
use std::collections::BTreeMap;

const MAX_PAGES: usize = 8;
const MAX_SCOPES: usize = 129;
type Key = (i64, i64, i64);

#[derive(Default)]
struct Columns {
    days: Vec<i64>,
    scopes: Vec<i64>,
    domains: Vec<i64>,
    counts: Vec<i64>,
    bytes: Vec<Vec<u8>>,
}

impl Columns {
    fn push(&mut self, (day, scope, domain): Key, count: i64, bytes: Vec<u8>) {
        self.days.push(day);
        self.scopes.push(scope);
        self.domains.push(domain);
        self.counts.push(count);
        self.bytes.push(bytes);
    }
}

fn coalesce(pages: &[AccountReachProjection]) -> Result<BTreeMap<Key, ReachDelta>, ExposureError> {
    use std::collections::btree_map::Entry;
    if pages.len() > MAX_PAGES {
        return Err(ExposureError::Invalid);
    }
    let mut groups = BTreeMap::<Key, ReachDelta>::new();
    for page in pages {
        if page.day_ms < 0 || page.day_ms % 86_400_000 != 0 || page.scopes.len() > MAX_SCOPES {
            return Err(ExposureError::Invalid);
        }
        for (scope, delta) in &page.scopes {
            let scope = match *scope {
                ReachScope::Site => 0,
                ReachScope::Book(book) if book > 0 => book,
                ReachScope::Book(_) => return Err(ExposureError::Invalid),
            };
            let domain =
                i64::try_from(delta.sketch.domain()).map_err(|_| ExposureError::Invalid)?;
            if domain <= 0
                || !(1..=128).contains(&delta.covered_views)
                || delta.sketch.precision() != DEFAULT_REACH_PRECISION
            {
                return Err(ExposureError::Invalid);
            }
            match groups.entry((page.day_ms, scope, domain)) {
                Entry::Vacant(entry) => {
                    entry.insert(ReachDelta {
                        covered_views: delta.covered_views,
                        sketch: delta.sketch.clone(),
                    });
                }
                Entry::Occupied(mut entry) => {
                    let row = entry.get_mut();
                    row.covered_views = row
                        .covered_views
                        .checked_add(delta.covered_views)
                        .ok_or(ExposureError::Unavailable)?;
                    row.sketch
                        .merge(&delta.sketch)
                        .map_err(|_| ExposureError::Unavailable)?;
                }
            }
        }
    }
    Ok(groups)
}

impl PgFlowEngine {
    /// Candidate only. Fixed isolated schema, installed solely by the PG fixture.
    /// Must share the exact worker transaction; never retry a committed delta.
    #[doc(hidden)]
    pub async fn apply_candidate_reach(
        tx: &mut Transaction<'_, Postgres>,
        pages: &[AccountReachProjection],
    ) -> Result<usize, ExposureError> {
        Self::write_reach(tx, pages, false).await
    }

    pub(super) async fn write_reach(
        tx: &mut Transaction<'_, Postgres>,
        pages: &[AccountReachProjection],
        installed: bool,
    ) -> Result<usize, ExposureError> {
        let mut groups = coalesce(pages)?;
        if installed && !groups.is_empty() {
            // Invalidated generations cannot come back after a delayed replay.
            let floor: i64 = sqlx::query_scalar(
                "SELECT GREATEST(valid_from_ms,
                 (floor(extract(epoch FROM now())/86400)::bigint+1-keep_days)*86400000)
                 FROM public.flow_reach_policy WHERE singleton",
            )
            .fetch_one(&mut **tx)
            .await?;
            groups.retain(|(day, _, _), _| *day >= floor);
        }
        let prefix = if installed {
            "public.flow_reach_"
        } else {
            "flow_reach_candidate."
        };
        let touched = if installed {
            ",updated_at=clock_timestamp()"
        } else {
            ""
        };
        if groups.is_empty() {
            return Ok(0);
        }
        let mut incoming = Columns::default();
        for (&key, delta) in &groups {
            incoming.push(key, delta.covered_views, delta.sketch.encode());
        }

        // All writers serialize first on the same ordered coverage keys.
        // This also fences concurrent creation of previously absent sketches.
        let coverage = sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO {prefix}coverage AS coverage(day_ms,scope,domain,covered_views)
             SELECT * FROM unnest($1::bigint[],$2::bigint[],$3::bigint[],$4::bigint[])
             ORDER BY 1,2,3 ON CONFLICT(day_ms,scope,domain) DO UPDATE
             SET covered_views=coverage.covered_views+excluded.covered_views{touched}",
        )))
        .bind(&incoming.days)
        .bind(&incoming.scopes)
        .bind(&incoming.domains)
        .bind(&incoming.counts)
        .execute(&mut **tx)
        .await?;
        if coverage.rows_affected() != groups.len() as u64 {
            return Err(ExposureError::Unavailable);
        }
        let inserted = sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO {prefix}sketch(day_ms,scope,domain,bytes)
             SELECT * FROM unnest($1::bigint[],$2::bigint[],$3::bigint[],$4::bytea[])
             ORDER BY 1,2,3 ON CONFLICT DO NOTHING",
        )))
        .bind(&incoming.days)
        .bind(&incoming.scopes)
        .bind(&incoming.domains)
        .bind(&incoming.bytes)
        .execute(&mut **tx)
        .await?
        .rows_affected() as usize;
        if inserted == groups.len() {
            return Ok(inserted);
        }

        let rows: Vec<(i64, i64, i64, Vec<u8>)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT s.day_ms,s.scope,s.domain,s.bytes
             FROM {prefix}sketch s
             JOIN unnest($1::bigint[],$2::bigint[],$3::bigint[]) k(day_ms,scope,domain)
             USING(day_ms,scope,domain) ORDER BY s.day_ms,s.scope,s.domain FOR UPDATE OF s",
        )))
        .bind(&incoming.days)
        .bind(&incoming.scopes)
        .bind(&incoming.domains)
        .fetch_all(&mut **tx)
        .await?;
        if rows.len() != groups.len() {
            return Err(ExposureError::Unavailable);
        }
        let mut changed = Columns::default();
        for (day, scope, domain, bytes) in rows {
            let key = (day, scope, domain);
            let delta = groups.get(&key).ok_or(ExposureError::Unavailable)?;
            let mut sketch = ReachSketch::decode(&bytes).map_err(|_| ExposureError::Unavailable)?;
            if sketch
                .merge(&delta.sketch)
                .map_err(|_| ExposureError::Unavailable)?
            {
                changed.push(key, 0, sketch.encode());
            }
        }
        if !changed.days.is_empty() {
            let updated = sqlx::query(sqlx::AssertSqlSafe(format!(
                "UPDATE {prefix}sketch s SET bytes=k.bytes
                 FROM unnest($1::bigint[],$2::bigint[],$3::bigint[],$4::bytea[])
                 k(day_ms,scope,domain,bytes)
                 WHERE (s.day_ms,s.scope,s.domain)=(k.day_ms,k.scope,k.domain)",
            )))
            .bind(&changed.days)
            .bind(&changed.scopes)
            .bind(&changed.domains)
            .bind(&changed.bytes)
            .execute(&mut **tx)
            .await?;
            if updated.rows_affected() != changed.days.len() as u64 {
                return Err(ExposureError::Unavailable);
            }
        }
        Ok(inserted + changed.days.len())
    }
}
