//! S023: renewable lease, never resurrect an expired epoch.
//! SKIP LOCKED avoids blocking on our own finalization transaction.
use super::{ImportJobsError, ImportLease, PgImportJobs};

impl PgImportJobs {
    pub async fn renew_lease(
        &self,
        job: i64,
        epoch: i64,
    ) -> Result<ImportLease, ImportJobsError> {
        if job <= 0 || epoch <= 0 {
            return Err(ImportJobsError::Invalid);
        }
        let state: String = sqlx::query_scalar(
            "WITH candidate AS MATERIALIZED (
                 SELECT id,status,lease_epoch,locked_until
                 FROM chapter_import_jobs WHERE id=$1 FOR UPDATE SKIP LOCKED
             ), renewed AS (
                 UPDATE chapter_import_jobs j
                 SET locked_until=GREATEST(j.locked_until,
                       clock_timestamp()+INTERVAL '120 seconds'),
                     updated_at=clock_timestamp()
                 FROM candidate c WHERE j.id=c.id AND c.lease_epoch=$2
                   AND c.status='running' AND c.locked_until>clock_timestamp()
                 RETURNING j.id
             )
             SELECT CASE
                 WHEN EXISTS(SELECT 1 FROM renewed) THEN 'renewed'
                 WHEN EXISTS(SELECT 1 FROM candidate WHERE lease_epoch=$2 AND status='succeeded')
                   THEN 'succeeded'
                 WHEN EXISTS(SELECT 1 FROM candidate WHERE lease_epoch=$2 AND status='failed')
                   THEN 'failed'
                 WHEN EXISTS(SELECT 1 FROM candidate WHERE lease_epoch=$2 AND status='queued')
                   THEN 'retried'
                 WHEN NOT EXISTS(SELECT 1 FROM candidate)
                   AND EXISTS(SELECT 1 FROM chapter_import_jobs
                              WHERE id=$1 AND lease_epoch=$2 AND status='running')
                   THEN 'busy'
                 ELSE 'lost' END",
        )
        .bind(job)
        .bind(epoch)
        .fetch_one(&self.pool)
        .await
        .map_err(|_| ImportJobsError::Unavailable)?;
        Ok(match state.as_str() {
            "renewed" => ImportLease::Renewed,
            "busy" => ImportLease::Busy,
            "succeeded" => ImportLease::Succeeded,
            "failed" => ImportLease::Failed,
            "retried" => ImportLease::Retried,
            "lost" => ImportLease::Lost,
            _ => return Err(ImportJobsError::Unavailable),
        })
    }
}
