//! AUTH-READ: durable, rebuildable SEO sweep ownership. No reader authority.
use super::{
    seo_chapter_evidence::{SeoEvidenceScan, SeoEvidenceWindow},
    PgSearch, SearchError,
};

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
        self.settle_seo_batch(lease, scan, false).await
    }

    pub async fn settle_seo_batch(
        &self,
        lease: SeoSweepLease,
        scan: SeoEvidenceScan,
        full_event_page: bool,
    ) -> Result<bool, SearchError> {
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
        let result = sqlx::query(
            "UPDATE seo_chapter_sweep_checkpoint
             SET after_chapter_id=$5,lease_until=NULL,
                 next_step_at=CASE WHEN $5=through_chapter_id AND NOT $6
                     THEN clock_timestamp()+interval '60 seconds'
                     ELSE clock_timestamp()+interval '1 second' END
             WHERE render_generation=$1 AND lease_epoch=$2
               AND after_chapter_id=$3 AND through_chapter_id=$4
               AND lease_until>clock_timestamp()",
        )
        .bind(w.render_generation)
        .bind(lease.epoch)
        .bind(after)
        .bind(through)
        .bind(next)
        .bind(full_event_page)
        .execute(&self.pool)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        Ok(result.rows_affected() == 1)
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
