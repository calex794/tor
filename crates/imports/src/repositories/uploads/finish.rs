//! Final handoff and cleanup share the same upload lease and command identity.
use super::*;

const FINISH: i16 = -1;
const DISCARD: i16 = -2;

#[derive(Debug)]
pub struct FinishLease {
    actor: i64,
    book: i64,
    command: String,
    epoch: i64,
    pub root: String,
    pub spec: UploadSpec,
}

#[derive(Debug)]
pub struct DiscardLease {
    actor: i64,
    book: i64,
    command: String,
    epoch: i64,
    pub root: String,
    pub parts: usize,
}

impl PgImportUploads {
    pub async fn queued_job(
        &self,
        actor: i64,
        book: i64,
        command: &str,
    ) -> Result<Option<i64>, ImportJobsError> {
        selected_root(actor, book, command).ok_or(ImportJobsError::Invalid)?;
        sqlx::query_scalar(
            "SELECT j.id FROM chapter_import_upload_sessions s
             JOIN chapter_import_jobs j ON j.actor_user_id=s.actor_user_id
                AND j.command_key=s.command_key AND j.book_id=s.book_id
             WHERE s.actor_user_id=$1 AND s.book_id=$2 AND s.command_key=$3
               AND s.phase='queued' AND j.source_filename=$4",
        )
        .bind(actor)
        .bind(book)
        .bind(command)
        .bind(SOURCE_FILENAME)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)
    }

    pub async fn claim_finish(
        &self,
        actor: i64,
        book: i64,
        command: &str,
    ) -> Result<FinishLease, ImportJobsError> {
        let root = selected_root(actor, book, command).ok_or(ImportJobsError::Invalid)?;
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let current = owner_header(&mut tx, actor, book).await?;
        let row = lock_session(&mut tx, actor, command)
            .await?
            .ok_or(ImportJobsError::Missing)?;
        if row.book_id != book {
            return Err(ImportJobsError::Missing);
        }
        row.require_open()?;
        let spec = row.spec()?;
        let full = (1_i64 << spec.manifest.parts().len()) - 1;
        if row.busy || row.verified_mask != full || spec.reviewed != current {
            return Err(ImportJobsError::Conflict);
        }
        verify_digest(&mut tx, actor, book, &spec.reviewed_digest).await?;
        let epoch = acquire(&mut tx, actor, command, FINISH).await?;
        tx.commit().await.map_err(db_error)?;
        Ok(FinishLease {
            actor,
            book,
            command: command.to_owned(),
            epoch,
            root,
            spec,
        })
    }

    /// Called only after the exact manifest has been verified in private S3.
    /// The job and handoff receipt commit together. The final chapter writer
    /// still must perform its independent reviewed-state and rights checks.
    pub async fn commit_finish(
        &self,
        lease: &FinishLease,
        parent_trace_id: Option<u128>,
    ) -> Result<i64, ImportJobsError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let current = owner_header(&mut tx, lease.actor, lease.book).await?;
        let row = lock_session(&mut tx, lease.actor, &lease.command)
            .await?
            .ok_or(ImportJobsError::Missing)?;
        row.require_open()?;
        let spec = row.spec()?;
        if row.book_id != lease.book
            || row.lease_epoch != lease.epoch
            || row.lease_op != Some(FINISH)
            || !row.busy
            || spec != lease.spec
            || spec.reviewed != current
            || row.verified_mask != (1_i64 << spec.manifest.parts().len()) - 1
        {
            return Err(ImportJobsError::Conflict);
        }
        verify_digest(&mut tx, lease.actor, lease.book, &spec.reviewed_digest).await?;
        let bytes = spec.manifest.encode();
        let hash: [u8; 32] = Sha256::digest(&bytes).into();
        let job: i64 = sqlx::query_scalar(
            "INSERT INTO chapter_import_jobs
               (actor_user_id,book_id,command_key,source_key,source_filename,
                source_sha256,source_bytes,approved_fingerprint,expected_chapter_count,
                parent_trace_id)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) RETURNING id",
        )
        .bind(lease.actor)
        .bind(lease.book)
        .bind(&lease.command)
        .bind(&lease.root)
        .bind(SOURCE_FILENAME)
        .bind(hash.as_slice())
        .bind(bytes.len() as i64)
        .bind(spec.fingerprint.as_slice())
        .bind(spec.manifest.chapters() as i32)
        .bind(parent_trace_id.map(|id| id.to_be_bytes().to_vec()))
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        let changed = sqlx::query(
            "UPDATE chapter_import_upload_sessions
             SET phase='queued',lease_op=NULL,lease_until=NULL
             WHERE actor_user_id=$1 AND command_key=$2 AND lease_epoch=$3
               AND phase='open' AND lease_op=-1 AND expires_at>clock_timestamp()
               AND lease_until>clock_timestamp()",
        )
        .bind(lease.actor)
        .bind(&lease.command)
        .bind(lease.epoch)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        if changed.rows_affected() != 1 {
            return Err(ImportJobsError::Conflict);
        }
        tx.commit().await.map_err(db_error)?;
        Ok(job)
    }

    /// Cancel an unqueued upload. Do not steal a running I/O lease. A
    /// discarded command is a tombstone; it can never stage fresh objects.
    pub async fn claim_discard(
        &self,
        actor: i64,
        book: i64,
        command: &str,
    ) -> Result<DiscardLease, ImportJobsError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        owner_header(&mut tx, actor, book).await?;
        let lease = claim_discard_locked(&mut tx, actor, book, command).await?;
        tx.commit().await.map_err(db_error)?;
        Ok(lease)
    }

    /// Reap at most one expired upload (or retry a failed cleanup). Never
    /// delete a root handed to the queue. No S3 call is made inside this tx.
    pub async fn claim_expired(&self) -> Result<Option<DiscardLease>, ImportJobsError> {
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let candidate = sqlx::query_as::<_, (i64, i64, String)>(
            "SELECT actor_user_id,book_id,command_key FROM chapter_import_upload_sessions
             WHERE phase IN ('open','discarding')
               AND (phase='discarding' OR expires_at<=clock_timestamp())
               AND (lease_until IS NULL OR lease_until<=clock_timestamp())
             ORDER BY expires_at,actor_user_id,command_key
             FOR UPDATE SKIP LOCKED LIMIT 1",
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?;
        let Some((actor, book, command)) = candidate else {
            return Ok(None);
        };
        let lease = claim_discard_locked(&mut tx, actor, book, &command).await?;
        tx.commit().await.map_err(db_error)?;
        Ok(Some(lease))
    }

    /// Only call after successful deletion of all deterministic slots and
    /// the manifest. On failure retain discarding state and retry after expiry.
    pub async fn complete_discard(&self, lease: &DiscardLease) -> Result<bool, ImportJobsError> {
        let changed = sqlx::query(
            "UPDATE chapter_import_upload_sessions
             SET phase='discarded',lease_op=NULL,lease_until=NULL
             WHERE actor_user_id=$1 AND book_id=$2 AND command_key=$3 AND lease_epoch=$4
               AND phase='discarding' AND lease_op=-2 AND lease_until>clock_timestamp()",
        )
        .bind(lease.actor)
        .bind(lease.book)
        .bind(&lease.command)
        .bind(lease.epoch)
        .execute(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(changed.rows_affected() == 1)
    }
}

async fn claim_discard_locked(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    book: i64,
    command: &str,
) -> Result<DiscardLease, ImportJobsError> {
    let root = selected_root(actor, book, command).ok_or(ImportJobsError::Invalid)?;
    let row = lock_session(tx, actor, command)
        .await?
        .ok_or(ImportJobsError::Missing)?;
    if row.book_id != book {
        return Err(ImportJobsError::Missing);
    }
    if row.busy || !matches!(row.phase.as_str(), "open" | "discarding") {
        return Err(ImportJobsError::Conflict);
    }
    let referenced: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM chapter_import_jobs WHERE source_key=$1)")
            .bind(&root)
            .fetch_one(&mut **tx)
            .await
            .map_err(db_error)?;
    if referenced {
        return Err(ImportJobsError::Conflict);
    }
    let parts = row.spec()?.manifest.parts().len();
    // Update phase and operation together to satisfy the DB phase/lease check.
    let epoch = sqlx::query_scalar(
        "UPDATE chapter_import_upload_sessions
         SET phase='discarding',lease_epoch=lease_epoch+1,lease_op=$3,
             lease_until=clock_timestamp()+INTERVAL '120 seconds'
         WHERE actor_user_id=$1 AND command_key=$2 RETURNING lease_epoch",
    )
    .bind(actor)
    .bind(command)
    .bind(DISCARD)
    .fetch_one(&mut **tx)
    .await
    .map_err(db_error)?;
    Ok(DiscardLease {
        actor,
        book,
        command: command.to_owned(),
        epoch,
        root,
        parts,
    })
}
