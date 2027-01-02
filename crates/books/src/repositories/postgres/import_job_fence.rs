//! S023: the caller has locked the job row FOR UPDATE. Verify the lease
//! against the database wall clock AFTER lock acquisition, not the timestamp
//! at which the transaction started. Once admitted, the exclusive row lock
//! fences the whole atomic commit; an elapsed lease cannot be reclaimed while
//! this transaction owns that lock.
use crate::services::authoring::AuthorError;
use sqlx::{Postgres, Transaction};

pub(crate) async fn require_live(
    tx: &mut Transaction<'_, Postgres>,
    job_id: i64,
    epoch: i64,
) -> Result<(), AuthorError> {
    let live: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM chapter_import_jobs
         WHERE id=$1 AND lease_epoch=$2 AND status='running'
           AND locked_until>clock_timestamp())",
    )
    .bind(job_id)
    .bind(epoch)
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if !live {
        return Err(AuthorError::Conflict);
    }
    Ok(())
}
