//! Reserve sequence identities and bounded source metadata, never live chapters.
use super::{write_error, PgFreeS3Publication, VerifiedFreeImportEdition};
use crate::services::{
    authoring::AuthorError,
    chapter_file_import::{
        fingerprint_for_mode, is_append_after, ChapterImportMode, ImportedChapter,
    },
};
use sha2::{Digest, Sha256};
use sqlx::Row;

pub struct PreparedFreeImportEdition {
    pub chapter_id: i64,
    pub version_id: i64,
    pub verified: bool,
}

impl PgFreeS3Publication {
    pub async fn prepare_import(
        &self,
        actor: i64,
        book: i64,
        key: &str,
        chapters: &[ImportedChapter],
    ) -> Result<Vec<PreparedFreeImportEdition>, AuthorError> {
        self.prepare_import_mode(actor, book, key, chapters, ChapterImportMode::DraftBook)
            .await
    }

    pub async fn prepare_public_append(
        &self,
        actor: i64,
        book: i64,
        key: &str,
        chapters: &[ImportedChapter],
    ) -> Result<Vec<PreparedFreeImportEdition>, AuthorError> {
        self.prepare_import_mode(
            actor,
            book,
            key,
            chapters,
            ChapterImportMode::PublishedAppend,
        )
        .await
    }

    pub async fn prepare_import_mode(
        &self,
        actor: i64,
        book: i64,
        key: &str,
        chapters: &[ImportedChapter],
        mode: ChapterImportMode,
    ) -> Result<Vec<PreparedFreeImportEdition>, AuthorError> {
        super::super::postgres::chapter_batch_import::validate_batch(actor, book, key, chapters)?;
        let digest = fingerprint_for_mode(mode, book, chapters);
        let mut tx = self.pool.begin().await.map_err(write_error)?;
        let visibility: Option<String> = sqlx::query_scalar(
            "SELECT visibility FROM books
            WHERE id=$1 AND owner_user_id=$2 AND NOT admin_hold AND NOT is_deleted FOR UPDATE",
        )
        .bind(book)
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await
        .map_err(write_error)?;
        let visibility = visibility.ok_or(AuthorError::Missing)?;
        let old=sqlx::query("SELECT r.chapter_id,r.version_id,r.book_id,r.batch_sha256,
            EXISTS(SELECT 1 FROM free_chapter_import_uploads f
                WHERE f.version_id=r.version_id AND f.content_sha256=r.content_sha256
                  AND f.size_bytes=r.size_bytes) AS finished
            FROM free_chapter_import_reservations r WHERE user_id=$1 AND command_key=$2 ORDER BY chapter_index")
            .bind(actor).bind(key).fetch_all(&mut *tx).await.map_err(write_error)?;
        if !old.is_empty() {
            if old.len() != chapters.len() {
                return Err(AuthorError::Conflict);
            }
            let mut result = Vec::with_capacity(old.len());
            for row in old {
                let hash: Vec<u8> = row.try_get("batch_sha256").map_err(write_error)?;
                let old_book: i64 = row.try_get("book_id").map_err(write_error)?;
                if old_book != book || hash != digest {
                    return Err(AuthorError::Conflict);
                }
                result.push(PreparedFreeImportEdition {
                    chapter_id: row.try_get("chapter_id").map_err(write_error)?,
                    version_id: row.try_get("version_id").map_err(write_error)?,
                    verified: row.try_get("finished").map_err(write_error)?,
                });
            }
            tx.commit().await.map_err(write_error)?;
            return Ok(result);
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
                .fetch_one(&mut *tx)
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
        .fetch_one(&mut *tx)
        .await
        .map_err(write_error)?;
        if used {
            return Err(AuthorError::Conflict);
        }
        // Only bounded metadata crosses into PostgreSQL, never chapter bodies.
        // JSON preserves the individual variable-length UTF-16 block arrays.
        let mut input = Vec::with_capacity(chapters.len());
        for (index, source) in chapters.iter().enumerate() {
            let shape = super::super::version_shape::shape(&source.body)?;
            if !(1..=200).contains(&shape.block_utf16_lengths.len())
                || !(1..=200_000).contains(&source.body.len())
            {
                return Err(AuthorError::Conflict);
            }
            input.push(serde_json::json!({
                "chapter_index": index,
                "chapter_no": source.number,
                "title": source.title,
                "content_sha256": format!("{:x}", Sha256::digest(source.body.as_bytes())),
                "size_bytes": source.body.len(),
                "block_utf16_lengths": shape.block_utf16_lengths,
                "last_readable_block_index": shape.last_readable_block_index,
                "last_readable_char_offset": shape.last_readable_char_offset,
            }));
        }
        let payload = serde_json::to_string(&input).map_err(|_| AuthorError::Invalid)?;
        let rows = sqlx::query_as::<_, (i32, i64, i64)>(
            "WITH reserved AS (
                INSERT INTO free_chapter_import_reservations
                  (user_id,command_key,book_id,chapter_index,chapter_id,version_id,
                   chapter_no,title,batch_sha256,content_sha256,size_bytes,
                   block_utf16_lengths,last_readable_block_index,last_readable_char_offset)
                SELECT $1,$2,$3,s.chapter_index,
                  nextval(pg_get_serial_sequence('chapters','id')),
                  nextval(pg_get_serial_sequence('chapter_versions','id')),
                  s.chapter_no,s.title,$4,decode(s.content_sha256,'hex'),s.size_bytes,
                  s.block_utf16_lengths,s.last_readable_block_index,s.last_readable_char_offset
                FROM jsonb_to_recordset($5::text::jsonb) AS s(
                  chapter_index integer,chapter_no integer,title text,content_sha256 text,
                  size_bytes bigint,block_utf16_lengths integer[],
                  last_readable_block_index integer,last_readable_char_offset integer)
                ORDER BY s.chapter_index
                RETURNING chapter_index,chapter_id,version_id
            )
            SELECT chapter_index,chapter_id,version_id FROM reserved ORDER BY chapter_index",
        )
        .bind(actor)
        .bind(key)
        .bind(book)
        .bind(digest.as_slice())
        .bind(payload)
        .fetch_all(&mut *tx)
        .await
        .map_err(write_error)?;
        if rows.len() != chapters.len() {
            return Err(AuthorError::Conflict);
        }
        let mut result = Vec::with_capacity(rows.len());
        for (index, (saved_index, chapter_id, version_id)) in rows.into_iter().enumerate() {
            if usize::try_from(saved_index).ok() != Some(index) {
                return Err(AuthorError::Conflict);
            }
            result.push(PreparedFreeImportEdition {
                chapter_id,
                version_id,
                verified: false,
            });
        }
        tx.commit().await.map_err(write_error)?;
        Ok(result)
    }

    pub async fn mark_import_verified(
        &self,
        actor: i64,
        key: &str,
        bucket: &str,
        edition: &VerifiedFreeImportEdition,
    ) -> Result<(), AuthorError> {
        let size = i64::try_from(edition.size_bytes).map_err(|_| AuthorError::Invalid)?;
        let inserted = sqlx::query_scalar::<_, i64>(
            "INSERT INTO free_chapter_import_uploads(version_id,bucket,content_sha256,size_bytes)
             SELECT r.version_id,$3,r.content_sha256,r.size_bytes
             FROM free_chapter_import_reservations r
             WHERE r.user_id=$1 AND r.command_key=$2 AND r.version_id=$4 AND r.chapter_id=$5
               AND r.content_sha256=$6 AND r.size_bytes=$7
             ON CONFLICT(version_id) DO NOTHING RETURNING version_id",
        )
        .bind(actor)
        .bind(key)
        .bind(bucket)
        .bind(edition.version_id)
        .bind(edition.chapter_id)
        .bind(edition.sha256.as_slice())
        .bind(size)
        .fetch_optional(&self.pool)
        .await
        .map_err(write_error)?;
        // An inserted immutable receipt is already exact. A conflict or
        // concurrent retry must recheck the committed row in a new statement.
        if inserted.is_some() {
            return Ok(());
        }
        let exact: bool = sqlx::query_scalar(
            "SELECT EXISTS(
                SELECT 1 FROM free_chapter_import_uploads u
                JOIN free_chapter_import_reservations r ON r.version_id=u.version_id
                WHERE r.user_id=$1 AND r.command_key=$2 AND u.bucket=$3
                  AND r.version_id=$4 AND r.chapter_id=$5
                  AND r.content_sha256=$6 AND r.size_bytes=$7
                  AND u.content_sha256=r.content_sha256 AND u.size_bytes=r.size_bytes
            )",
        )
        .bind(actor)
        .bind(key)
        .bind(bucket)
        .bind(edition.version_id)
        .bind(edition.chapter_id)
        .bind(edition.sha256.as_slice())
        .bind(size)
        .fetch_one(&self.pool)
        .await
        .map_err(write_error)?;
        if exact {
            Ok(())
        } else {
            Err(AuthorError::Conflict)
        }
    }
}
