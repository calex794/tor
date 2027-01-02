//! Uploads precede one atomic B import transaction. No connection is held during S3.
use super::{write_error, PgFreeS3Publication};
use crate::services::{
    authoring::{valid_command_key, AuthorError},
    chapter_file_import::{
        fingerprint_for_mode, is_append_after, mode_for_fingerprint, ChapterImportMode,
        ImportedChapter,
    },
};
use sqlx::{PgConnection, Postgres, Row, Transaction};

pub struct VerifiedFreeImportEdition {
    pub chapter_id: i64,
    pub version_id: i64,
    pub sha256: [u8; 32],
    pub size_bytes: u64,
}

impl PgFreeS3Publication {
    /// Job fence, all B pointers and G succeeded state commit together.
    pub async fn finish_import_job(
        &self,
        job: (i64, i64),
        chapters: &[ImportedChapter],
        bucket: &str,
        editions: &[VerifiedFreeImportEdition],
    ) -> Result<usize, AuthorError> {
        let (job_id, epoch) = job;
        if job_id <= 0 || epoch <= 0 {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self.pool.begin().await.map_err(write_error)?;
        let row=sqlx::query("SELECT status,lease_epoch,actor_user_id,book_id,command_key,
            approved_fingerprint,expected_chapter_count,source_filename,COALESCE(locked_until>now(),false) AS lease_valid
            FROM chapter_import_jobs WHERE id=$1 FOR UPDATE")
            .bind(job_id).fetch_optional(&mut *tx).await.map_err(write_error)?.ok_or(AuthorError::Conflict)?;
        let status: String = row.try_get("status").map_err(write_error)?;
        let current: i64 = row.try_get("lease_epoch").map_err(write_error)?;
        let actor: i64 = row.try_get("actor_user_id").map_err(write_error)?;
        let book: i64 = row.try_get("book_id").map_err(write_error)?;
        let key: String = row.try_get("command_key").map_err(write_error)?;
        let hash: Vec<u8> = row.try_get("approved_fingerprint").map_err(write_error)?;
        let count: i32 = row.try_get("expected_chapter_count").map_err(write_error)?;
        let valid: bool = row.try_get("lease_valid").map_err(write_error)?;
        let mode = mode_for_fingerprint(book, chapters, &hash).ok_or(AuthorError::Conflict)?;
        if status != "running"
            || current != epoch
            || !valid
            || usize::try_from(count).ok() != Some(chapters.len())
        {
            return Err(AuthorError::Conflict);
        }
        let source_filename: String = row.try_get("source_filename").map_err(write_error)?;
        crate::repositories::postgres::import_toc::verify_reviewed_import(
            &mut tx, job_id, actor, book, mode, &source_filename,
        )
        .await?;
        let saved = finish_transaction(
            &mut tx,
            ImportBatch {
                actor,
                book,
                key: &key,
                chapters,
                bucket,
                editions,
                mode,
            },
        )
        .await?;
        let saved_count = i32::try_from(saved).map_err(|_| AuthorError::Invalid)?;
        let changed = sqlx::query(
            "UPDATE chapter_import_jobs SET status='succeeded',locked_until=NULL,
            saved_count=$3,last_error_code=NULL,updated_at=now(),finished_at=now()
            WHERE id=$1 AND lease_epoch=$2 AND status='running' AND locked_until>now()",
        )
        .bind(job_id)
        .bind(epoch)
        .bind(saved_count)
        .execute(&mut *tx)
        .await
        .map_err(write_error)?;
        if changed.rows_affected() != 1 {
            return Err(AuthorError::Conflict);
        }
        tx.commit().await.map_err(write_error)?;
        Ok(saved)
    }

    pub async fn finish_import(
        &self,
        actor: i64,
        book: i64,
        key: &str,
        chapters: &[ImportedChapter],
        bucket: &str,
        editions: &[VerifiedFreeImportEdition],
    ) -> Result<usize, AuthorError> {
        self.finish_import_mode(ImportBatch {
            actor,
            book,
            key,
            chapters,
            bucket,
            editions,
            mode: ChapterImportMode::DraftBook,
        })
        .await
    }

    /// Verified SINGLE editions only; never publishes appended chapters.
    pub async fn finish_public_append(
        &self,
        actor: i64,
        book: i64,
        key: &str,
        chapters: &[ImportedChapter],
        bucket: &str,
        editions: &[VerifiedFreeImportEdition],
    ) -> Result<usize, AuthorError> {
        self.finish_import_mode(ImportBatch {
            actor,
            book,
            key,
            chapters,
            bucket,
            editions,
            mode: ChapterImportMode::PublishedAppend,
        })
        .await
    }

    pub async fn finish_immediate_append(
        &self,
        actor: i64,
        book: i64,
        key: &str,
        chapters: &[ImportedChapter],
        bucket: &str,
        editions: &[VerifiedFreeImportEdition],
    ) -> Result<usize, AuthorError> {
        self.finish_import_mode(ImportBatch {
            actor,
            book,
            key,
            chapters,
            bucket,
            editions,
            mode: ChapterImportMode::ImmediateAppend,
        })
        .await
    }

    async fn finish_import_mode(&self, batch: ImportBatch<'_>) -> Result<usize, AuthorError> {
        let mut tx = self.pool.begin().await.map_err(write_error)?;
        let saved = finish_transaction(&mut tx, batch).await?;
        tx.commit().await.map_err(write_error)?;
        Ok(saved)
    }
}

struct ImportBatch<'a> {
    actor: i64,
    book: i64,
    key: &'a str,
    chapters: &'a [ImportedChapter],
    bucket: &'a str,
    editions: &'a [VerifiedFreeImportEdition],
    mode: ChapterImportMode,
}

async fn finish_transaction(
    connection: &mut Transaction<'_, Postgres>,
    batch: ImportBatch<'_>,
) -> Result<usize, AuthorError> {
    let ImportBatch {
        actor,
        book,
        key,
        chapters,
        bucket,
        editions,
        mode,
    } = batch;
    if actor <= 0
        || book <= 0
        || !valid_command_key(key)
        || chapters.is_empty()
        || chapters.len() != editions.len()
    {
        return Err(AuthorError::Invalid);
    }
    let chapter_count = i32::try_from(chapters.len()).map_err(|_| AuthorError::Invalid)?;
    let digest = fingerprint_for_mode(mode, book, chapters);
    let visibility: Option<String> = sqlx::query_scalar(
        "SELECT visibility FROM books
            WHERE id=$1 AND owner_user_id=$2 AND NOT admin_hold AND NOT is_deleted FOR UPDATE",
    )
    .bind(book)
    .bind(actor)
    .fetch_optional(&mut **connection)
    .await
    .map_err(write_error)?;
    let visibility = visibility.ok_or(AuthorError::Missing)?;
    if let Some(old) = sqlx::query(
        "SELECT book_id,content_sha256,chapter_count
            FROM chapter_import_batches WHERE user_id=$1 AND command_key=$2 FOR UPDATE",
    )
    .bind(actor)
    .bind(key)
    .fetch_optional(&mut **connection)
    .await
    .map_err(write_error)?
    {
        let old_book: i64 = old.try_get("book_id").map_err(write_error)?;
        let old_hash: Vec<u8> = old.try_get("content_sha256").map_err(write_error)?;
        let count: i32 = old.try_get("chapter_count").map_err(write_error)?;
        if old_book != book || old_hash != digest || count != chapter_count {
            return Err(AuthorError::Conflict);
        }
        return Ok(chapters.len());
    }
    match mode {
        ChapterImportMode::DraftBook if visibility == "draft" => (),
        ChapterImportMode::PublishedAppend | ChapterImportMode::ImmediateAppend
            if visibility == "public" =>
        {
            let last: i32 = sqlx::query_scalar(
                "SELECT COALESCE(MAX(chapter_no),0) FROM chapters WHERE book_id=$1",
            )
            .bind(book)
            .fetch_one(&mut **connection)
            .await
            .map_err(write_error)?;
            if !is_append_after(last, chapters) {
                return Err(AuthorError::Conflict);
            }
        }
        _ => return Err(AuthorError::Conflict),
    }
    let numbers: Vec<i32> = chapters.iter().map(|c| c.number).collect();
    let used: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM chapters WHERE book_id=$1 AND chapter_no=ANY($2::int[]))",
    )
    .bind(book)
    .bind(&numbers)
    .fetch_one(&mut **connection)
    .await
    .map_err(write_error)?;
    if used {
        return Err(AuthorError::Conflict);
    }
    verify_and_materialize(
        connection,
        ImportBatch {
            actor,
            book,
            key,
            chapters,
            bucket,
            editions,
            mode,
        },
        &digest,
    )
    .await?;
    if mode == ChapterImportMode::ImmediateAppend {
        let released: Vec<_> = editions.iter().map(|edition| edition.chapter_id).collect();
        let versions: Vec<_> = editions.iter().map(|edition| edition.version_id).collect();
        super::super::postgres::chapter_outbox::enqueue_import_first_releases(
            connection, book, actor, &released, &versions,
        )
        .await?;
    }
    sqlx::query(
        "INSERT INTO chapter_import_batches
            (user_id,command_key,book_id,content_sha256,chapter_count) VALUES($1,$2,$3,$4,$5)",
    )
    .bind(actor)
    .bind(key)
    .bind(book)
    .bind(digest.as_slice())
    .bind(chapter_count)
    .execute(&mut **connection)
    .await
    .map_err(write_error)?;
    Ok(chapters.len())
}

fn require_batch_count(
    result: sqlx::postgres::PgQueryResult,
    expected: usize,
) -> Result<(), AuthorError> {
    if result.rows_affected() != expected as u64 {
        return Err(AuthorError::Conflict);
    }
    Ok(())
}

/// All reservation and upload rows are immutable. Verify every exact receipt
/// before materialization; keep the book lock and optional job fence owned
/// by the caller. Separate statements preserve table dependency order and
/// all existing row-level guards.
async fn verify_and_materialize(
    connection: &mut PgConnection,
    batch: ImportBatch<'_>,
    digest: &[u8; 32],
) -> Result<(), AuthorError> {
    let ImportBatch {
        actor,
        book,
        key,
        chapters,
        bucket,
        editions,
        mode,
    } = batch;
    let mut expected: Vec<_> = chapters.iter().zip(editions).collect();
    expected.sort_unstable_by_key(|(_, edition)| edition.version_id);
    let versions: Vec<_> = expected
        .iter()
        .map(|(_, edition)| edition.version_id)
        .collect();
    if versions.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(AuthorError::Conflict);
    }
    let rows = sqlx::query_as::<_, (i64, i64, i32, String, Vec<u8>, i64)>(
        "SELECT r.chapter_id,r.version_id,r.chapter_no,r.title,r.content_sha256,r.size_bytes
         FROM free_chapter_import_reservations r
         JOIN free_chapter_import_uploads u ON u.version_id=r.version_id
         WHERE r.user_id=$1 AND r.book_id=$2 AND r.command_key=$3
           AND r.batch_sha256=$4 AND u.bucket=$5
           AND r.version_id=ANY($6::bigint[])
           AND u.content_sha256=r.content_sha256 AND u.size_bytes=r.size_bytes
         ORDER BY r.version_id",
    )
    .bind(actor)
    .bind(book)
    .bind(key)
    .bind(digest.as_slice())
    .bind(bucket)
    .bind(&versions)
    .fetch_all(&mut *connection)
    .await
    .map_err(write_error)?;
    if rows.len() != expected.len() {
        return Err(AuthorError::Conflict);
    }
    for ((chapter, version, number, title, sha, size), (source, edition)) in
        rows.iter().zip(expected)
    {
        if *chapter != edition.chapter_id
            || *version != edition.version_id
            || *number != source.number
            || title != &source.title
            || sha.as_slice() != edition.sha256.as_slice()
            || u64::try_from(*size).ok() != Some(edition.size_bytes)
        {
            return Err(AuthorError::Conflict);
        }
    }

    // Only the validated immutable reservation IDs are used below. No new
    // storage authority, schema, body data, or cross-book lookup is added.
    let count = versions.len();
    let visibility = match mode {
        ChapterImportMode::DraftBook | ChapterImportMode::ImmediateAppend => "public",
        ChapterImportMode::PublishedAppend => "draft",
    };
    let inserted = sqlx::query(
        "INSERT INTO chapters
         (id,book_id,chapter_no,title,visibility,access_level,price_amount,edit_revision)
         SELECT chapter_id,book_id,chapter_no,title,$2,'free',0,1
         FROM free_chapter_import_reservations WHERE version_id=ANY($1::bigint[])
         ORDER BY chapter_index",
    )
    .bind(&versions)
    .bind(visibility)
    .execute(&mut *connection)
    .await
    .map_err(write_error)?;
    require_batch_count(inserted, count)?;

    let inserted = sqlx::query(
        "INSERT INTO chapter_versions(id,chapter_id,version_no,content_sha256)
         SELECT version_id,chapter_id,1,content_sha256
         FROM free_chapter_import_reservations WHERE version_id=ANY($1::bigint[])
         ORDER BY chapter_index",
    )
    .bind(&versions)
    .execute(&mut *connection)
    .await
    .map_err(write_error)?;
    require_batch_count(inserted, count)?;

    let inserted = sqlx::query(
        "INSERT INTO chapter_version_content_shapes
         (chapter_id,version_id,content_sha256,block_utf16_lengths,last_readable_block_index,last_readable_char_offset)
         SELECT chapter_id,version_id,content_sha256,block_utf16_lengths,last_readable_block_index,last_readable_char_offset
         FROM free_chapter_import_reservations WHERE version_id=ANY($1::bigint[])
         ORDER BY chapter_index",
    )
    .bind(&versions)
    .execute(&mut *connection)
    .await
    .map_err(write_error)?;
    require_batch_count(inserted, count)?;

    let inserted = sqlx::query(
        "INSERT INTO free_chapter_storage_objects
         (chapter_id,version_id,bucket,object_key,sha256,size_bytes)
         SELECT chapter_id,version_id,$2,
                'private/free-chapters/'||chapter_id::text||'/'||version_id::text||'.md',
                content_sha256,size_bytes
         FROM free_chapter_import_reservations WHERE version_id=ANY($1::bigint[])
         ORDER BY chapter_index",
    )
    .bind(&versions)
    .bind(bucket)
    .execute(&mut *connection)
    .await
    .map_err(write_error)?;
    require_batch_count(inserted, count)?;

    let pointer_sql = match mode {
        ChapterImportMode::DraftBook | ChapterImportMode::ImmediateAppend => {
            "INSERT INTO chapter_publications(chapter_id,version_id)
             SELECT chapter_id,version_id FROM free_chapter_import_reservations
             WHERE version_id=ANY($1::bigint[]) ORDER BY chapter_index"
        }
        ChapterImportMode::PublishedAppend => {
            "INSERT INTO chapter_working_drafts(chapter_id,version_id)
             SELECT chapter_id,version_id FROM free_chapter_import_reservations
             WHERE version_id=ANY($1::bigint[]) ORDER BY chapter_index"
        }
    };
    let inserted = sqlx::query(pointer_sql)
        .bind(&versions)
        .execute(&mut *connection)
        .await
        .map_err(write_error)?;
    require_batch_count(inserted, count)?;

    if mode == ChapterImportMode::PublishedAppend {
        return Ok(());
    }
    // Preserve the original final visibility update, rather than assuming
    // the initial value alone is enough for database observers.
    let updated = sqlx::query(
        "UPDATE chapters c SET visibility='public'
         FROM free_chapter_import_reservations r
         WHERE r.version_id=ANY($1::bigint[]) AND c.id=r.chapter_id",
    )
    .bind(&versions)
    .execute(&mut *connection)
    .await
    .map_err(write_error)?;
    require_batch_count(updated, count)
}
