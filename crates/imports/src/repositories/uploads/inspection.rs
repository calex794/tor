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
