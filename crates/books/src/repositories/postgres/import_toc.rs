//! S023: metadata-only owner projection for local chapter import.
//! Paging and the complete reviewed-state seal use the same SQL projection.
use super::PgAuthoring;
use crate::services::chapter_file_import::ChapterImportMode;
use sqlx::{Postgres, Transaction};
use crate::services::{
    author_toc::{ImportTocCursor, ImportTocEntry, ImportTocPage, ImportTocState},
    authoring::AuthorError,
};

#[derive(sqlx::FromRow)]
struct StoredEntry {
    number: i32,
    title: Option<String>,
    order_key: i64,
    state: String,
}

impl PgAuthoring {
    pub async fn import_toc_page(
        &self,
        actor: i64,
        book: i64,
        session_digest: &[u8; 32],
        after: Option<ImportTocCursor>,
        limit: u16,
    ) -> Result<ImportTocPage, AuthorError> {
        if actor <= 0 || book <= 0 {
            return Err(AuthorError::Missing);
        }
        if !(1..=100).contains(&limit) || after.is_some_and(|cursor| cursor.book != book) {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let (revision, highest, public_book, reader_visible_book): (i64, i32, bool, bool) =
            sqlx::query_as(
            "SELECT b.chapter_display_order_revision,
                        COALESCE((SELECT MAX(c.chapter_no)
                          FROM chapters c WHERE c.book_id=b.id),0),
                        b.visibility='public',
                        (b.visibility='public' AND b.visibility_status='active')
                 FROM books b JOIN users u ON u.id=b.owner_user_id
                 JOIN sessions sess ON sess.user_id=u.id AND sess.token_hash=$3
                    AND sess.revoked_at IS NULL AND sess.expires_at>now()
                 WHERE b.id=$1 AND b.owner_user_id=$2 AND u.account_state='active'
                    AND NOT b.is_deleted AND NOT b.admin_hold
                    AND b.visibility_status<>'blocked'
                    AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')",
        )
        .bind(book)
        .bind(actor)
        .bind(session_digest.as_slice())
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Missing)?;
        let after_key = if let Some(cursor) = after {
            if cursor.revision != revision
                || cursor.highest != highest
                || cursor.public_book != public_book
                || cursor.reader_visible_book != reader_visible_book
            {
                return Err(AuthorError::Conflict);
            }
            cursor.after
        } else {
            0
        };
        // Include tombstones in the occupied-number index; never expose their
        // titles. Read the actual TOC order, not the canonical chapter number.
        // No chapter bodies, storage keys, private URLs or paid editions are
        // returned. Publication state is projected from the existing pointers.
        let mut rows: Vec<StoredEntry> = sqlx::query_as(
            "SELECT number,title,order_key,state FROM tor_import_toc_rows($1,$2,$3,$4)
             ORDER BY order_key",
        )
        .bind(book)
        .bind(actor)
        .bind(after_key)
        .bind(i64::from(limit) + 1)
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let has_more = rows.len() > usize::from(limit);
        rows.truncate(usize::from(limit));
        let next = if has_more {
            rows.last().map(|row| {
                ImportTocCursor {
                    book,
                    revision,
                    highest,
                    public_book,
                    reader_visible_book,
                    after: row.order_key,
                }
                .encode()
            })
        } else {
            None
        };
        let entries = rows
            .into_iter()
            .map(|row| {
                let state = match row.state.as_str() {
                    "reserved" => ImportTocState::Reserved,
                    "published" => ImportTocState::Published,
                    "awaiting_approval" => ImportTocState::AwaitingApproval,
                    "delayed" => ImportTocState::Delayed,
                    "unavailable" => ImportTocState::Unavailable,
                    _ => return Err(AuthorError::Unavailable),
                };
                Ok(ImportTocEntry {
                    number: row.number,
                    title: row.title,
                    state,
                    order_key: row.order_key.to_string(),
                })
            })
            .collect::<Result<Vec<_>, AuthorError>>()?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(ImportTocPage {
            entries,
            next,
            display_order_revision: revision.to_string(),
            highest_number: highest,
            public_book,
            reader_visible_book,
        })
    }
}


/// Called after the queue row has been locked and before any chapter writes.
/// Legacy source jobs retain their existing contract. A structured job must
/// have an exact queued admission receipt, the same approved publication mode,
/// a live owner and the complete reviewed TOC. Hold the book writer lock
/// through the subsequent batch materialization and job success transaction.
pub(crate) async fn verify_reviewed_import(
    tx: &mut Transaction<'_, Postgres>,
    job_id: i64,
    actor: i64,
    book: i64,
    mode: ChapterImportMode,
    source_filename: &str,
) -> Result<(), AuthorError> {
    if source_filename != "selected.torimp" {
        return Ok(());
    }
    let locked: Option<i64> = sqlx::query_scalar(
        "SELECT b.id FROM books b JOIN users u ON u.id=b.owner_user_id
         WHERE b.id=$1 AND b.owner_user_id=$2 AND u.account_state='active'
           AND NOT b.is_deleted AND NOT b.admin_hold AND b.visibility_status<>'blocked'
           AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
         FOR UPDATE OF b FOR NO KEY UPDATE OF u",
    )
    .bind(book)
    .bind(actor)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if locked.is_none() {
        return Err(AuthorError::Conflict);
    }
    let exact: bool = sqlx::query_scalar(
        "SELECT EXISTS(
             SELECT 1 FROM chapter_import_jobs j
             JOIN chapter_import_upload_sessions s ON s.actor_user_id=j.actor_user_id
                 AND s.book_id=j.book_id AND s.command_key=j.command_key
             JOIN books b ON b.id=j.book_id
             WHERE j.id=$1 AND j.actor_user_id=$2 AND j.book_id=$3 AND s.phase='queued'
               AND s.fingerprint=j.approved_fingerprint
               AND sha256(s.manifest)=j.source_sha256 AND octet_length(s.manifest)=j.source_bytes
               AND s.public_book=$4 AND s.publish_now=$5
               AND s.public_book=(b.visibility='public')
               AND s.reader_visible_book=(b.visibility='public' AND b.visibility_status='active')
               AND s.reviewed_revision=b.chapter_display_order_revision
               AND s.reviewed_highest=COALESCE((SELECT MAX(c.chapter_no)
                                                FROM chapters c WHERE c.book_id=b.id),0)
               AND s.reviewed_digest=tor_import_toc_digest(b.id,j.actor_user_id)
         )",
    )
    .bind(job_id)
    .bind(actor)
    .bind(book)
    .bind(mode.is_public_append())
    .bind(mode == ChapterImportMode::ImmediateAppend)
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if !exact {
        return Err(AuthorError::Conflict);
    }
    Ok(())
}
