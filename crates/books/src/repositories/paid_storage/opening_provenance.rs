//! #1467: check encrypted archive provenance before preparing any opening.
//! No grants, storage traffic, publication change, or entitlement mutation.
use super::PgPaidStorage;
use crate::services::authoring::AuthorError;
use sqlx::{Postgres, Transaction};
use tor_contracts::paid_delivery::ChapterVersionRef;

impl PgPaidStorage {
    /// Metadata-only negative gate. Keep the Book lock through the eventual
    /// transition so checkout cannot introduce another pin between this check
    /// and publication. Later steps still need the trusted FREE byte receipt,
    /// exact authorization and safe archive delivery for both text and assets.
    pub async fn check_paid_opening_archive_provenance(
        tx: &mut Transaction<'_, Postgres>,
        book_id: i64,
        current: ChapterVersionRef,
    ) -> Result<(), AuthorError> {
        if book_id <= 0 {
            return Err(AuthorError::Invalid);
        }
        let book: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM books WHERE id=$1 AND visibility='public'
               AND NOT admin_hold AND NOT is_deleted
             FOR UPDATE",
        )
        .bind(book_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if book.is_none() {
            return Err(AuthorError::Conflict);
        }
        let proven: bool = sqlx::query_scalar(
            "WITH head AS (
                 SELECT c.id, p.version_id
                 FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id
                 WHERE c.id=$2 AND c.book_id=$1 AND p.version_id=$3
                   AND c.visibility='public' AND c.access_level='paid'
                   AND c.price_amount>0 AND NOT c.admin_hold AND NOT c.is_deleted
                   AND (c.reader_released_at IS NULL
                        OR c.reader_released_at<=clock_timestamp())
             ), keep AS (
                 SELECT version_id FROM head
                 UNION
                 SELECT p.version_id FROM tor_reader_purchases p
                 JOIN library_purchased_chapters l ON l.purchase_id=p.id
                     AND l.chapter_id=p.chapter_id AND l.user_id=p.user_id
                     AND l.active_version_id=p.original_version_id
                 LEFT JOIN chapter_purchase_revocations r ON r.purchase_id=p.id
                 WHERE p.chapter_id=$2 AND r.purchase_id IS NULL
             )
             SELECT EXISTS (SELECT 1 FROM head) AND NOT EXISTS (
                 SELECT 1 FROM keep k
                 LEFT JOIN chapter_versions v ON v.chapter_id=$2 AND v.id=k.version_id
                 LEFT JOIN chapter_encrypted_release_events e
                     ON e.chapter_id=v.chapter_id AND e.version_id=v.id
                     AND e.storage_object_id=v.storage_object_id
                 LEFT JOIN storage_objects o ON o.id=e.storage_object_id
                     AND o.state='attached' AND o.object_kind='chapter' AND o.codec='gzip'
                 WHERE o.id IS NULL OR EXISTS (
                     SELECT 1 FROM chapter_version_assets a
                     LEFT JOIN storage_objects image ON image.id=a.storage_object_id
                         AND image.state='attached' AND image.object_kind='chapter_asset'
                         AND image.codec='none'
                         AND image.object_aad=convert_to(
                             'tor.encrypted.asset.v1' || E'\\n' ||
                             a.chapter_id::text || E'\\n' ||
                             a.version_id::text || E'\\n' ||
                             image.id::text || E'\\n' ||
                             encode(image.plaintext_sha256,'hex') || E'\\n','UTF8')
                     WHERE a.chapter_id=$2 AND a.version_id=k.version_id AND image.id IS NULL
                 )
             )",
        )
        .bind(book_id)
        .bind(current.chapter_id.get())
        .bind(current.version_id.get())
        .fetch_one(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if proven {
            Ok(())
        } else {
            Err(AuthorError::Conflict)
        }
    }
}
