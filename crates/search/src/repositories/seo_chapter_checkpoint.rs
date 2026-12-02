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
                 AND to_regclass('seo_chapter_delivery_evidence_expiry_idx') IS NOT NULL",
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
                 next_step_at=CASE WHEN $5=through_chapter_id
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
        .execute(&self.pool)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        Ok(result.rows_affected() == 1)
    }
}
