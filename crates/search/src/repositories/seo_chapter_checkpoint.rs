//! AUTH-READ: durable, rebuildable SEO sweep ownership. No reader authority.
use super::{
    seo_chapter_evidence::{SeoEvidenceScan, SeoEvidenceWindow},
    PgSearch, SearchError,
};
use std::time::Duration;

/// One interval for the durable claim fence and the local worker. Only
/// successful work with spare pool capacity may shorten the normal pause.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SeoSweepPace {
    Regular,
    CatchUp(Duration),
    Retry,
}

impl SeoSweepPace {
    fn delay(self, finished: bool) -> Duration {
        if finished {
            return Duration::from_secs(60);
        }
        let millis = match self {
            Self::Regular => 1000,
            Self::Retry => 2000,
            Self::CatchUp(work) => work.as_millis().saturating_mul(3).clamp(150, 1000),
        };
        Duration::from_millis(u64::try_from(millis).unwrap_or(1000))
    }
}

/// An internal lease; only F can construct one from a successful claim.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SeoSweepLease {
    window: SeoEvidenceWindow,
    epoch: i64,
}

impl SeoSweepLease {
    pub fn window(&self) -> SeoEvidenceWindow {
        self.window
    }
}

impl PgSearch {
    /// Startup readiness only; never creates schema or claims a cursor.
    pub async fn probe_seo_sweep_schema(&self) -> Result<bool, SearchError> {
        if self.viewer_digest.is_some() {
            return Err(SearchError::Invalid);
        }
        sqlx::query_scalar(
            "SELECT to_regclass('seo_chapter_sweep_checkpoint') IS NOT NULL
                 AND to_regclass('seo_chapter_delivery_evidence') IS NOT NULL
                 AND to_regclass('seo_chapter_delivery_evidence_expiry_idx') IS NOT NULL
                 AND EXISTS (SELECT 1 FROM pg_index
                             WHERE indexrelid=to_regclass('seo_recent_publications_idx')
                               AND indisvalid AND indisready)
                 AND to_regclass('seo_chapter_rollout') IS NOT NULL
                 AND to_regclass('seo_chapter_rollout_audit') IS NOT NULL",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(|_| SearchError::Unavailable)
    }

    /// Sample before claiming, when the worker holds no connection.
    /// Leave room for an interactive request in the shared catalog pool.
    /// This is a scheduling hint, never a connection reservation.
    pub fn seo_sweep_has_capacity(&self) -> bool {
        let busy = (self.pool.size() as usize).saturating_sub(self.pool.num_idle());
        let limit = self.pool.options().get_max_connections() as usize;
        !self.pool.is_closed() && busy.saturating_add(1) < limit
    }

    /// One in-flight step per renderer generation. Capture the high-water
    /// mark at the beginning of each pass; never chase concurrent inserts.
    /// No transaction or connection is retained during source I/O.
    pub async fn claim_seo_sweep(
        &self,
        render_generation: i64,
    ) -> Result<Option<SeoSweepLease>, SearchError> {
        if self.viewer_digest.is_some() || render_generation <= 0 {
            return Err(SearchError::Invalid);
        }
        let row: Option<(i64, i64, i64, i64)> = sqlx::query_as(
            "INSERT INTO seo_chapter_sweep_checkpoint AS checkpoint
                 (render_generation,through_chapter_id,lease_epoch,lease_until)
             VALUES ($1,(SELECT COALESCE(MAX(id),0) FROM chapters),1,
                     clock_timestamp()+interval '60 seconds')
             ON CONFLICT (render_generation) DO UPDATE SET
                 after_chapter_id=CASE
                     WHEN checkpoint.after_chapter_id=checkpoint.through_chapter_id
                     THEN 0 ELSE checkpoint.after_chapter_id END,
                 through_chapter_id=CASE
                     WHEN checkpoint.after_chapter_id=checkpoint.through_chapter_id
                     THEN EXCLUDED.through_chapter_id ELSE checkpoint.through_chapter_id END,
                 lease_epoch=checkpoint.lease_epoch+1,
                 lease_until=clock_timestamp()+interval '60 seconds'
             WHERE (checkpoint.lease_until IS NULL OR checkpoint.lease_until<=clock_timestamp())
               AND checkpoint.next_step_at<=clock_timestamp()
             RETURNING render_generation,after_chapter_id,through_chapter_id,lease_epoch",
        )
        .bind(render_generation)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        row.map(|(generation, after, through, epoch)| {
            Ok(SeoSweepLease {
                window: SeoEvidenceWindow {
                    render_generation: generation,
                    after: u64::try_from(after).map_err(|_| SearchError::Unavailable)?,
                    through: u64::try_from(through).map_err(|_| SearchError::Unavailable)?,
                },
                epoch,
            })
        })
        .transpose()
    }

    /// Reject a stale/expired worker, a backward cursor, or a cursor outside
    /// the claimed high-water mark. Failed discovery leaves the lease intact
    /// and the next claim resumes the same step after expiry.
    pub async fn settle_seo_sweep(
        &self,
        lease: SeoSweepLease,
        scan: SeoEvidenceScan,
    ) -> Result<bool, SearchError> {
        self.settle_seo_batch(lease, scan, false, SeoSweepPace::Regular)
            .await
            .map(|delay| delay.is_some())
    }

    pub async fn settle_seo_batch(
        &self,
        lease: SeoSweepLease,
        scan: SeoEvidenceScan,
        pending_publications: bool,
        pace: SeoSweepPace,
    ) -> Result<Option<Duration>, SearchError> {
        let w = lease.window;
        if self.viewer_digest.is_some()
            || scan.next_after < w.after
            || scan.next_after > w.through
            || (scan.next_after == w.after && w.after != w.through)
            || scan
                .chapter_id
                .is_some_and(|id| id != scan.next_after || id <= w.after)
        {
            return Err(SearchError::Invalid);
        }
        let next = i64::try_from(scan.next_after).map_err(|_| SearchError::Invalid)?;
        let after = i64::try_from(w.after).map_err(|_| SearchError::Invalid)?;
        let through = i64::try_from(w.through).map_err(|_| SearchError::Invalid)?;
        let delay = pace.delay(next == through && !pending_publications);
        let millis = i32::try_from(delay.as_millis()).map_err(|_| SearchError::Invalid)?;
        let result = sqlx::query(
            "UPDATE seo_chapter_sweep_checkpoint
             SET after_chapter_id=$5,lease_until=NULL,
                 next_step_at=clock_timestamp()+$6::integer*interval '1 millisecond'
             WHERE render_generation=$1 AND lease_epoch=$2
               AND after_chapter_id=$3 AND through_chapter_id=$4
               AND lease_until>clock_timestamp()",
        )
        .bind(w.render_generation)
        .bind(lease.epoch)
        .bind(after)
        .bind(through)
        .bind(next)
        .bind(millis)
        .execute(&self.pool)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        Ok((result.rows_affected() == 1).then_some(delay))
    }
}

/// Recent publications are hints only. Never consume a notification lease
/// or accept an event payload as evidence of guest access.
#[derive(Debug)]
pub struct SeoPublication {
    chapter_id: i64,
    created_at: String,
    event_id: String,
}

impl SeoPublication {
    pub fn chapter_id(&self) -> Option<u64> {
        u64::try_from(self.chapter_id).ok().filter(|id| *id > 0)
    }
}

impl PgSearch {
    /// An independent event cursor under the same lease as the regular
    /// sweep. Late commits and older events are repaired by the full sweep.
    pub async fn seo_publications(
        &self,
        lease: SeoSweepLease,
    ) -> Result<Vec<SeoPublication>, SearchError> {
        if self.viewer_digest.is_some() {
            return Err(SearchError::Invalid);
        }
        let rows: Vec<(i64, String, String)> = sqlx::query_as(
            "SELECT e.aggregate_id,e.created_at::text,e.id::text
             FROM seo_chapter_sweep_checkpoint s
             CROSS JOIN LATERAL (
                 SELECT aggregate_id,created_at,id FROM outbox_events
                 WHERE event_type='ChapterPublished' AND aggregate_kind='chapter'
                   AND schema_version=1
                   AND created_at>=now()-interval '7 days' AND created_at<=now()
                   AND (created_at,id) > (COALESCE(s.publication_at,'-infinity'),
                        COALESCE(s.publication_id,'00000000-0000-0000-0000-000000000000'::uuid))
                 ORDER BY created_at,id LIMIT 4
             ) e
             WHERE s.render_generation=$1 AND s.lease_epoch=$2
               AND s.lease_until>clock_timestamp()
             ORDER BY e.created_at,e.id",
        )
        .bind(lease.window.render_generation)
        .bind(lease.epoch)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        Ok(rows
            .into_iter()
            .map(|(chapter_id, created_at, event_id)| SeoPublication {
                chapter_id,
                created_at,
                event_id,
            })
            .collect())
    }

    pub async fn settle_seo_publications(
        &self,
        lease: SeoSweepLease,
        last: &SeoPublication,
    ) -> Result<bool, SearchError> {
        if self.viewer_digest.is_some() {
            return Err(SearchError::Invalid);
        }
        let result = sqlx::query(
            "UPDATE seo_chapter_sweep_checkpoint
             SET publication_at=$3::timestamptz,publication_id=$4::uuid
             WHERE render_generation=$1 AND lease_epoch=$2
               AND lease_until>clock_timestamp()
               AND (publication_at IS NULL
                    OR (publication_at,publication_id)<($3::timestamptz,$4::uuid))",
        )
        .bind(lease.window.render_generation)
        .bind(lease.epoch)
        .bind(&last.created_at)
        .bind(&last.event_id)
        .execute(&self.pool)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        Ok(result.rows_affected() == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, SeoSweepPace::*};

    #[test]
    fn only_healthy_backlogs_get_a_shorter_pause() {
        let fast = CatchUp(Duration::from_millis(10));
        assert_eq!(fast.delay(false), Duration::from_millis(150));
        let steady = CatchUp(Duration::from_millis(120));
        assert_eq!(steady.delay(false), Duration::from_millis(360));
        let slow = CatchUp(Duration::from_secs(2));
        assert_eq!(slow.delay(false), Duration::from_secs(1));
        assert_eq!(Regular.delay(false), Duration::from_secs(1));
        assert_eq!(Retry.delay(false), Duration::from_secs(2));
        for pace in [fast, steady, slow, Regular, Retry] {
            assert_eq!(pace.delay(true), Duration::from_secs(60));
        }
    }
}
