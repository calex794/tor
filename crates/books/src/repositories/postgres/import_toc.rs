//! S023: metadata-only owner projection for local chapter import.
//! A cursor guards paging against changes to the display order, maximum
//! occupied number and publication mode. The eventual import command must
//! still verify the complete reviewed state under the book writer lock.
use super::{book_delayed_schedule::owner_queue_dates, PgAuthoring};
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
        let (revision, highest, public_book, reader_visible_book, awaiting_approval): (
            i64,
            i32,
            bool,
            bool,
            bool,
        ) = sqlx::query_as(
                "SELECT b.chapter_display_order_revision,
                        COALESCE((SELECT MAX(c.chapter_no)
                          FROM chapters c WHERE c.book_id=b.id),0),
                        b.visibility='public',
                        (b.visibility='public' AND b.visibility_status='active'),
                        (b.registration_approval_decision_id IS NULL
                         AND (b.visibility='draft' OR b.visibility_status='pending_moderation'))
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
            "SELECT c.chapter_no AS number,
                    CASE WHEN c.is_deleted OR c.admin_hold
                              OR c.author_draft_archived_at IS NOT NULL
                         THEN NULL ELSE c.title END AS title,
                    COALESCE(c.display_order_key,c.chapter_no::BIGINT*4294967296) AS order_key,
                    CASE WHEN c.is_deleted OR c.admin_hold
                              OR c.author_draft_archived_at IS NOT NULL THEN 'reserved'
                         WHEN c.author_republication_pending
                              OR c.reader_released_at>now()
                              OR EXISTS (SELECT 1 FROM chapter_scheduled_releases s
                                  WHERE s.chapter_id=c.id AND s.book_id=c.book_id
                                    AND s.owner_user_id=$4 AND s.status IN ('pending','claimed')
                                    AND c.visibility='draft' AND s.expected_revision=c.edit_revision
                                    AND s.version_id=d.version_id) THEN 'delayed'
                         WHEN $6::boolean AND (c.author_registration_release_pending
                                  OR (c.visibility='public' AND p.chapter_id IS NOT NULL))
                             THEN 'awaiting_approval'
                         WHEN c.visibility='public' AND p.chapter_id IS NOT NULL
                             THEN CASE WHEN $5::boolean THEN 'published' ELSE 'unavailable' END
                         ELSE 'unclassified' END AS state
             FROM chapters c
             LEFT JOIN chapter_publications p ON p.chapter_id=c.id
             LEFT JOIN chapter_working_drafts d ON d.chapter_id=c.id
             WHERE c.book_id=$1
               AND COALESCE(c.display_order_key,c.chapter_no::BIGINT*4294967296)>$2
             ORDER BY COALESCE(c.display_order_key,c.chapter_no::BIGINT*4294967296)
             LIMIT $3",
        )
        .bind(book)
        .bind(after_key)
        .bind(i64::from(limit) + 1)
        .bind(actor)
        .bind(reader_visible_book)
        .bind(awaiting_approval)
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
        // Reuse the canonical queue readiness projection rather than guessing
        // that every private working edition is in the delayed queue.
        let waiting: Vec<_> = rows
            .iter()
            .filter(|row| row.state == "unclassified")
            .map(|row| row.number)
            .collect();
        let queue = owner_queue_dates(&mut tx, book, &waiting).await?;
        let entries = rows
            .into_iter()
            .map(|row| {
                let state = match row.state.as_str() {
                    "reserved" => ImportTocState::Reserved,
                    "published" => ImportTocState::Published,
                    "awaiting_approval" => ImportTocState::AwaitingApproval,
                    "delayed" => ImportTocState::Delayed,
                    "unclassified" if queue.contains_key(&row.number) => ImportTocState::Delayed,
                    "unclassified" | "unavailable" => ImportTocState::Unavailable,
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
