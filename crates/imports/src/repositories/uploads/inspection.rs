//! S023 read-only exact-command recovery. A probe cannot admit, renew or
//! finish an upload, and does not touch the private object store.
use super::*;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UploadInspection {
    Missing,
    Uploading(UploadProgress),
    Expired,
    Discarding,
    Discarded,
    Queued(i64),
}

impl PgImportUploads {
    /// Cancel a command whose initial admission may have been lost. The
    /// book lock serializes with begin. No current-TOC match is needed for
    /// cancellation, and a tombstone cannot overwrite an admitted upload
    /// or a job. No object was authorized by this missing command.
    pub async fn abandon_unadmitted(
        &self,
        actor: i64,
        book: i64,
        command: &str,
        spec: &UploadSpec,
    ) -> Result<(), ImportJobsError> {
        selected_root(actor, book, command).ok_or(ImportJobsError::Invalid)?;
        if spec.reviewed.revision < 0
            || spec.reviewed.highest < 0
            || (spec.reviewed.reader_visible_book && !spec.reviewed.public_book)
            || (spec.publish_now && !spec.reviewed.public_book)
        {
            return Err(ImportJobsError::Invalid);
        }
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        owner_header(&mut tx, actor, book).await?;
        let has_job: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM chapter_import_jobs
                           WHERE actor_user_id=$1 AND command_key=$2)",
        )
        .bind(actor)
        .bind(command)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        if has_job {
            return Err(ImportJobsError::Conflict);
        }
        if let Some(row) = lock_session(&mut tx, actor, command).await? {
            if row.book_id != book || row.phase != "discarded" || row.spec()? != *spec {
                return Err(ImportJobsError::Conflict);
            }
            tx.commit().await.map_err(db_error)?;
            return Ok(());
        }
        let inserted = sqlx::query(
            "INSERT INTO chapter_import_upload_sessions
                (actor_user_id,book_id,command_key,manifest,fingerprint,
                 reviewed_revision,reviewed_highest,public_book,reader_visible_book,
                 publish_now,reviewed_digest,phase)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,'discarded')
             ON CONFLICT DO NOTHING",
        )
        .bind(actor)
        .bind(book)
        .bind(command)
        .bind(spec.manifest.encode())
        .bind(spec.fingerprint.as_slice())
        .bind(spec.reviewed.revision)
        .bind(spec.reviewed.highest)
        .bind(spec.reviewed.public_book)
        .bind(spec.reviewed.reader_visible_book)
        .bind(spec.publish_now)
        .bind(spec.reviewed_digest.as_slice())
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        if inserted.rows_affected() != 1 {
            return Err(ImportJobsError::Conflict);
        }
        tx.commit().await.map_err(db_error)?;
        Ok(())
    }

    pub async fn inspect(
        &self,
        actor: i64,
        book: i64,
        command: &str,
    ) -> Result<UploadInspection, ImportJobsError> {
        selected_root(actor, book, command).ok_or(ImportJobsError::Invalid)?;
        let row: Option<(String, bool, i64, Vec<u8>, Option<i64>)> = sqlx::query_as(
            "SELECT s.phase,s.expires_at>clock_timestamp(),s.verified_mask,s.manifest,j.id
             FROM chapter_import_upload_sessions s
             JOIN books b ON b.id=s.book_id AND b.owner_user_id=s.actor_user_id
             JOIN users u ON u.id=s.actor_user_id AND u.account_state='active'
             LEFT JOIN chapter_import_jobs j ON j.actor_user_id=s.actor_user_id
                 AND j.book_id=s.book_id AND j.command_key=s.command_key
                 AND j.source_filename=$4
             WHERE s.actor_user_id=$1 AND s.book_id=$2 AND s.command_key=$3",
        )
        .bind(actor)
        .bind(book)
        .bind(command)
        .bind(SOURCE_FILENAME)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?;
        let Some((phase, live, mask, manifest, job)) = row else {
            return Ok(UploadInspection::Missing);
        };
        match (phase.as_str(), live, job) {
            ("queued", _, Some(id)) => Ok(UploadInspection::Queued(id)),
            ("open", true, None) => {
                let manifest = SourceManifest::decode(&manifest)
                    .map_err(|_| ImportJobsError::Unavailable)?;
                Ok(UploadInspection::Uploading(UploadProgress {
                    verified_mask: u32::try_from(mask).map_err(|_| ImportJobsError::Unavailable)?,
                    parts: manifest.parts().len(),
                }))
            }
            ("open", false, None) => Ok(UploadInspection::Expired),
            ("discarding", _, None) => Ok(UploadInspection::Discarding),
            ("discarded", _, None) => Ok(UploadInspection::Discarded),
            _ => Err(ImportJobsError::Unavailable),
        }
    }
}
