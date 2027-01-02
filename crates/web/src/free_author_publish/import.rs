//! B reserves hidden IDs; G verifies all objects; B commits the whole batch.
use super::*;
use tor_books::{
    repositories::free_s3_publish::{
        FreeImportTransport, ImportTransportRequest, VerifiedFreeImportEdition,
    },
    services::chapter_file_import::{mode_for_fingerprint, ChapterImportMode, ImportedChapter},
};

impl<S: FreeChapterStore> PgFreeAuthorPublisher<S> {
    pub async fn import_free_batch(
        &self,
        actor: i64,
        book: i64,
        key: &str,
        chapters: &[ImportedChapter],
    ) -> Result<usize, AuthorError> {
        let editions = self
            .prepare_import(actor, book, key, chapters, ChapterImportMode::DraftBook)
            .await?;
        self.repository
            .finish_import(actor, book, key, chapters, &self.bucket, &editions)
            .await
    }

    /// Append to a public book as private working drafts after verified SINGLE
    /// uploads. The caller must explicitly select this mode.
    pub async fn append_public_free_batch(
        &self,
        actor: i64,
        book: i64,
        key: &str,
        chapters: &[ImportedChapter],
    ) -> Result<usize, AuthorError> {
        let editions = self
            .prepare_import(
                actor,
                book,
                key,
                chapters,
                ChapterImportMode::PublishedAppend,
            )
            .await?;
        self.repository
            .finish_public_append(actor, book, key, chapters, &self.bucket, &editions)
            .await
    }

    pub async fn publish_imported_free_batch(
        &self,
        actor: i64,
        book: i64,
        key: &str,
        chapters: &[ImportedChapter],
    ) -> Result<usize, AuthorError> {
        let editions = self
            .prepare_import(
                actor,
                book,
                key,
                chapters,
                ChapterImportMode::ImmediateAppend,
            )
            .await?;
        self.repository
            .finish_immediate_append(actor, book, key, chapters, &self.bucket, &editions)
            .await
    }

    pub async fn import_queued_batch(
        &self,
        claim: &tor_imports::domain::ChapterImportClaim,
        chapters: &[ImportedChapter],
    ) -> Result<usize, AuthorError> {
        if self
            .repository
            .select_import_transport(ImportTransportRequest {
                job: (claim.job_id, claim.epoch),
                actor: claim.actor_id,
                book: claim.book_id,
                command_key: &claim.command_key,
                chapters,
                prefer_pack: false,
            })
            .await?
            != FreeImportTransport::Single
        {
            return Err(AuthorError::Conflict);
        }
        let mode = mode_for_fingerprint(claim.book_id, chapters, &claim.approved_fingerprint)
            .ok_or(AuthorError::Conflict)?;
        crate::chapter_import_worker::activity::progress();
        let editions = self
            .prepare_import(
                claim.actor_id,
                claim.book_id,
                &claim.command_key,
                chapters,
                mode,
            )
            .await?;
        crate::chapter_import_worker::activity::progress();
        self.repository
            .finish_import_job(
                (claim.job_id, claim.epoch),
                chapters,
                &self.bucket,
                &editions,
            )
            .await
    }

    async fn prepare_import(
        &self,
        actor: i64,
        book: i64,
        key: &str,
        chapters: &[ImportedChapter],
        mode: ChapterImportMode,
    ) -> Result<Vec<VerifiedFreeImportEdition>, AuthorError> {
        if chapters.is_empty() || !tor_books::services::authoring::valid_command_key(key) {
            return Err(AuthorError::Invalid);
        }
        let pending = self
            .repository
            .prepare_import_mode(actor, book, key, chapters, mode)
            .await?;
        crate::chapter_import_worker::activity::progress();
        let destinations = chapters
            .iter()
            .zip(pending)
            .map(|(chapter, pending)| {
                FreeChapterObject::for_markdown(
                    pending.chapter_id,
                    pending.version_id,
                    &chapter.body,
                )
                .map(|object| (chapter, pending, object))
                .map_err(map_storage)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let keys: Vec<_> = destinations
            .iter()
            .map(|(_, _, object)| object.key())
            .collect();
        let keys: Vec<_> = keys.iter().map(String::as_str).collect();
        self.reserve_s3_keys(&keys).await?;
        crate::chapter_import_worker::activity::progress();
        let mut editions = Vec::with_capacity(chapters.len());
        for (chapter, pending, object) in destinations {
            if pending.verified {
                // A durable checkpoint is not proof that the object still
                // exists. Recheck bytes before committing any live pointer.
                self.store
                    .get_verified(&object)
                    .await
                    .map_err(map_storage)?;
            } else {
                upload_and_verify(&self.store, &object, &chapter.body)
                    .await
                    .map_err(map_storage)?;
            }
            let edition = VerifiedFreeImportEdition {
                chapter_id: object.chapter_id(),
                version_id: object.version_id(),
                sha256: *object.sha256(),
                size_bytes: object.size_bytes(),
            };
            self.repository
                .mark_import_verified(actor, key, &self.bucket, &edition)
                .await?;
            editions.push(edition);
            // The immutable verified receipt is a real progress checkpoint.
            // Retried attempts still re-GET and verify previous objects.
            crate::chapter_import_worker::activity::progress();
        }
        Ok(editions)
    }
}
