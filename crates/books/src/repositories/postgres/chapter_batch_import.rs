//! H-09/S023: all-or-nothing chapter import, optionally finalized with its queue row.
use super::PgAuthoring;
use crate::services::{
    authoring::{valid_command_key, AuthorError},
    chapter_file_import::{
        fingerprint_for_mode, is_append_after, mode_for_fingerprint, ChapterImportMode,
        ImportedChapter,
    },
};
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Row, Transaction};
use std::collections::HashSet;

pub(crate) fn validate_batch(
    actor: i64,
    book_id: i64,
    command_key: &str,
    chapters: &[ImportedChapter],
) -> Result<(), AuthorError> {
    if actor <= 0 || book_id <= 0 || !valid_command_key(command_key) || chapters.is_empty() {
        return Err(AuthorError::Invalid);
    }
    let mut seen = HashSet::new();
    for chapter in chapters {
        if !(1..=1_000_000).contains(&chapter.number)
            || !seen.insert(chapter.number)
            || !(1..=200).contains(&chapter.title.chars().count())
            || chapter.title.chars().any(char::is_control)
            || !(1..=50_000).contains(&chapter.body.chars().count())
            || chapter.body.contains('\0')
        {
            return Err(AuthorError::Invalid);
        }
    }
    Ok(())
}

/// Caller owns the transaction. This is the only code path that creates the batch
/// tombstone and every chapter/version/publication pointer.
async fn import_batch_in_transaction(
    connection: &mut Transaction<'_, Postgres>,
    actor: i64,
    book_id: i64,
    command_key: &str,
    chapters: &[ImportedChapter],
    mode: ChapterImportMode,
    progress: &(dyn Fn() + Send + Sync),
) -> Result<usize, AuthorError> {
    let digest = fingerprint_for_mode(mode, book_id, chapters);
    // A single book lock excludes concurrent publication and other writers.
    // A missing or unowned book is identically hidden from this caller.
    let visibility: Option<String> = sqlx::query_scalar(
        "SELECT visibility FROM books
         WHERE id=$1 AND owner_user_id=$2 AND NOT admin_hold AND NOT is_deleted
         FOR UPDATE",
    )
    .bind(book_id)
    .bind(actor)
    .fetch_optional(&mut **connection)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    let visibility = visibility.ok_or(AuthorError::Missing)?;

    let old = sqlx::query(
        "SELECT book_id,content_sha256,chapter_count
         FROM chapter_import_batches
         WHERE user_id=$1 AND command_key=$2 FOR UPDATE",
    )
    .bind(actor)
    .bind(command_key)
    .fetch_optional(&mut **connection)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if let Some(old) = old {
        let old_book: i64 = old
            .try_get("book_id")
            .map_err(|_| AuthorError::Unavailable)?;
        let old_hash: Vec<u8> = old
            .try_get("content_sha256")
            .map_err(|_| AuthorError::Unavailable)?;
        let count: i32 = old
            .try_get("chapter_count")
            .map_err(|_| AuthorError::Unavailable)?;
        if old_book != book_id
            || old_hash.as_slice() != digest.as_slice()
            || usize::try_from(count).ok() != Some(chapters.len())
        {
            return Err(AuthorError::Conflict);
        }
        return Ok(chapters.len());
    }
    match mode {
        ChapterImportMode::DraftBook if visibility == "draft" => (),
        ChapterImportMode::PublishedAppend | ChapterImportMode::ImmediateAppend
            if visibility == "public" =>
        {
            // Include tombstones and pending chapters: chapter_no is never
            // reusable merely because a chapter is hidden from the TOC.
            let last: i32 = sqlx::query_scalar(
                "SELECT COALESCE(MAX(chapter_no),0) FROM chapters WHERE book_id=$1",
            )
            .bind(book_id)
            .fetch_one(&mut **connection)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
            if !is_append_after(last, chapters) {
                return Err(AuthorError::Conflict);
            }
        }
        _ => return Err(AuthorError::Conflict),
    }

    sqlx::query(
        "INSERT INTO chapter_import_batches
         (user_id,command_key,book_id,content_sha256,chapter_count)
         VALUES ($1,$2,$3,$4,$5)",
    )
    .bind(actor)
    .bind(command_key)
    .bind(book_id)
    .bind(digest.as_slice())
    .bind(i32::try_from(chapters.len()).map_err(|_| AuthorError::Invalid)?)
    .execute(&mut **connection)
    .await
    .map_err(|_| AuthorError::Unavailable)?;

    let chapter_visibility = match mode {
        ChapterImportMode::DraftBook | ChapterImportMode::ImmediateAppend => "public",
        ChapterImportMode::PublishedAppend => "draft",
    };
    let mut released = Vec::new();
    let mut versions = Vec::new();
    for chapter in chapters {
        let chapter_id: i64 = sqlx::query_scalar(
            "INSERT INTO chapters
             (book_id,chapter_no,title,visibility,access_level,price_amount,edit_revision)
             VALUES ($1,$2,$3,$4,'free',0,1) RETURNING id",
        )
        .bind(book_id)
        .bind(chapter.number)
        .bind(&chapter.title)
        .bind(chapter_visibility)
        .fetch_one(&mut **connection)
        .await
        .map_err(|error| match error {
            sqlx::Error::Database(ref db) if db.code().as_deref() == Some("23505") => {
                AuthorError::Conflict
            }
            _ => AuthorError::Unavailable,
        })?;
        let body_sha: [u8; 32] = Sha256::digest(chapter.body.as_bytes()).into();
        let version_id: i64 = sqlx::query_scalar(
            "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown,content_sha256)
             VALUES ($1,1,$2,$3) RETURNING id",
        )
        .bind(chapter_id)
        .bind(&chapter.body)
        .bind(body_sha.as_slice())
        .fetch_one(&mut **connection)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        // Only a separately confirmed immediate append creates public
        // pointers and first-release events for the already public book.
        let pointer_sql = match mode {
            ChapterImportMode::DraftBook | ChapterImportMode::ImmediateAppend => {
                "INSERT INTO chapter_publications(chapter_id,version_id) VALUES ($1,$2)"
            }
            ChapterImportMode::PublishedAppend => {
                "INSERT INTO chapter_working_drafts(chapter_id,version_id) VALUES ($1,$2)"
            }
        };
        sqlx::query(pointer_sql)
            .bind(chapter_id)
            .bind(version_id)
            .execute(&mut **connection)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        if mode == ChapterImportMode::ImmediateAppend {
            released.push(chapter_id);
            versions.push(version_id);
        }
        progress();
    }
    if mode == ChapterImportMode::ImmediateAppend {
        super::chapter_outbox::enqueue_import_first_releases(
            connection, book_id, actor, &released, &versions,
        )
        .await?;
    }
    Ok(chapters.len())
}

impl PgAuthoring {
    /// Read-only preview hint. Final writers recheck under the book lock.
    pub async fn public_append_last_number(
        &self,
        actor: i64,
        book: i64,
    ) -> Result<i32, AuthorError> {
        sqlx::query_scalar(
            "SELECT COALESCE((SELECT MAX(c.chapter_no) FROM chapters c WHERE c.book_id=b.id),0)
             FROM books b WHERE b.id=$1 AND b.owner_user_id=$2 AND b.visibility='public'
               AND NOT b.admin_hold AND NOT b.is_deleted",
        )
        .bind(book)
        .bind(actor)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Missing)
    }

    pub async fn import_draft_chapter_batch(
        &self,
        actor: i64,
        book_id: i64,
        command_key: &str,
        chapters: &[ImportedChapter],
    ) -> Result<usize, AuthorError> {
        validate_batch(actor, book_id, command_key, chapters)?;
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let saved = import_batch_in_transaction(
            &mut tx,
            actor,
            book_id,
            command_key,
            chapters,
            ChapterImportMode::DraftBook,
            &|| {},
        )
        .await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(saved)
    }

    /// Explicit PostgreSQL-only append primitive. S3 deployments must use
    /// their verified bodyless writer instead.
    pub async fn append_public_chapter_batch(
        &self,
        actor: i64,
        book_id: i64,
        command_key: &str,
        chapters: &[ImportedChapter],
    ) -> Result<usize, AuthorError> {
        self.append_public_chapter_batch_mode(
            actor,
            book_id,
            command_key,
            chapters,
            ChapterImportMode::PublishedAppend,
        )
        .await
    }

    pub async fn publish_imported_chapter_batch(
        &self,
        actor: i64,
        book_id: i64,
        command_key: &str,
        chapters: &[ImportedChapter],
    ) -> Result<usize, AuthorError> {
        self.append_public_chapter_batch_mode(
            actor,
            book_id,
            command_key,
            chapters,
            ChapterImportMode::ImmediateAppend,
        )
        .await
    }

    async fn append_public_chapter_batch_mode(
        &self,
        actor: i64,
        book_id: i64,
        command_key: &str,
        chapters: &[ImportedChapter],
        mode: ChapterImportMode,
    ) -> Result<usize, AuthorError> {
        validate_batch(actor, book_id, command_key, chapters)?;
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let saved =
            import_batch_in_transaction(&mut tx, actor, book_id, command_key, chapters, mode, &|| {})
                .await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(saved)
    }

    /// G's durable job fence, B's batch command, all chapter versions and
    /// succeeded state share ONE transaction. The job row is locked first:
    /// cancellation either wins before this transaction (zero chapters) or
    /// waits and observes succeeded (no false cancellation).
    pub async fn complete_chapter_import_job(
        &self,
        job_id: i64,
        epoch: i64,
        chapters: &[ImportedChapter],
    ) -> Result<usize, AuthorError> {
        self.complete_chapter_import_job_with_progress(job_id, epoch, chapters, &|| {})
            .await
    }

    /// The callback only reports in-memory progress. It must not perform
    /// network I/O or publish the uncommitted chapters to another caller.
    pub async fn complete_chapter_import_job_with_progress(
        &self,
        job_id: i64,
        epoch: i64,
        chapters: &[ImportedChapter],
        progress: &(dyn Fn() + Send + Sync),
    ) -> Result<usize, AuthorError> {
        if job_id <= 0 || epoch <= 0 {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let row = sqlx::query(
            "SELECT status,lease_epoch,actor_user_id,book_id,command_key,
                    approved_fingerprint,expected_chapter_count,source_filename
             FROM chapter_import_jobs WHERE id=$1 FOR UPDATE",
        )
        .bind(job_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Conflict)?;
        let status: String = row
            .try_get("status")
            .map_err(|_| AuthorError::Unavailable)?;
        let current_epoch: i64 = row
            .try_get("lease_epoch")
            .map_err(|_| AuthorError::Unavailable)?;
        let actor: i64 = row
            .try_get("actor_user_id")
            .map_err(|_| AuthorError::Unavailable)?;
        let book: i64 = row
            .try_get("book_id")
            .map_err(|_| AuthorError::Unavailable)?;
        let command_key: String = row
            .try_get("command_key")
            .map_err(|_| AuthorError::Unavailable)?;
        let approved: Vec<u8> = row
            .try_get("approved_fingerprint")
            .map_err(|_| AuthorError::Unavailable)?;
        let count: i32 = row
            .try_get("expected_chapter_count")
            .map_err(|_| AuthorError::Unavailable)?;
        super::import_job_fence::require_live(&mut tx, job_id, epoch).await?;
        validate_batch(actor, book, &command_key, chapters)?;
        let mode = mode_for_fingerprint(book, chapters, &approved).ok_or(AuthorError::Conflict)?;
        if status != "running"
            || current_epoch != epoch
            || usize::try_from(count).ok() != Some(chapters.len())
        {
            return Err(AuthorError::Conflict);
        }

        let source_filename: String = row
            .try_get("source_filename")
            .map_err(|_| AuthorError::Unavailable)?;
        super::import_toc::verify_reviewed_import(
            &mut tx, job_id, actor, book, mode, &source_filename,
        )
        .await?;
        let saved =
            import_batch_in_transaction(
                &mut tx, actor, book, &command_key, chapters, mode, progress,
            )
            .await?;
        let updated = sqlx::query(
            "UPDATE chapter_import_jobs SET status='succeeded',locked_until=NULL,
                    saved_count=$3,last_error_code=NULL,updated_at=clock_timestamp(),finished_at=clock_timestamp()
             WHERE id=$1 AND lease_epoch=$2 AND status='running'",
        )
        .bind(job_id)
        .bind(epoch)
        .bind(i32::try_from(saved).map_err(|_| AuthorError::Invalid)?)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if updated.rows_affected() != 1 {
            return Err(AuthorError::Conflict);
        }
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(saved)
    }
}
