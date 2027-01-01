//! BOOK-UNIFY: preseal an exact S3-only edition before approval.
//! Never grant a reader pointer, historical attachment or first release here.
use super::{map_write, PgPaidStorage};
use crate::services::authoring::AuthorError;
use sqlx::{Postgres, Transaction};

/// Return true only for the owner of a not-yet-approved registration draft.
/// Preserve existing public-book behavior and the closed-book conflict.
pub(super) async fn lock_paid_author_book(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    book: i64,
    allow_registration_draft: bool,
) -> Result<bool, AuthorError> {
    let state: Option<String> = sqlx::query_scalar(
        "SELECT CASE WHEN visibility='public' THEN 'public'
                     WHEN $3 AND visibility='draft' AND registration_requires_review
                       AND registration_approval_decision_id IS NULL
                       AND visibility_status IN ('pending_moderation','hidden')
                       AND lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                     THEN 'registration_draft' ELSE 'closed' END
         FROM books WHERE id=$1 AND owner_user_id=$2
           AND NOT admin_hold AND NOT is_deleted FOR UPDATE",
    )
    .bind(book)
    .bind(actor)
    .bind(allow_registration_draft)
    .fetch_optional(&mut **tx)
    .await
    .map_err(map_write)?;
    match state.as_deref() {
        Some("public") => Ok(false),
        Some("registration_draft") => Ok(true),
        Some(_) => Err(AuthorError::Conflict),
        None => Err(AuthorError::Missing),
    }
}

/// The reservation's mode is immutable across the approval boundary.
pub(super) async fn require_unreleased_registration_stage(
    tx: &mut Transaction<'_, Postgres>,
    chapter: i64,
    version: i64,
    chapter_state: (&str, i64, Option<i64>),
    mode: (bool, bool),
) -> Result<(), AuthorError> {
    let (visibility, revision, current) = chapter_state;
    let (initial, registration_draft) = mode;
    if visibility != "draft" || revision != 1 || current.is_some() {
        return Err(AuthorError::Conflict);
    }
    let eligible: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM chapter_versions v JOIN chapters c ON c.id=v.chapter_id
            JOIN books b ON b.id=c.book_id
            WHERE v.chapter_id=$1 AND v.id=$2 AND v.version_no=1
              AND v.body_markdown IS NULL AND NOT c.author_republication_pending
              AND c.author_draft_archived_at IS NULL
              AND c.author_registration_release_pending=$3
              AND ($4 OR (b.visibility='public' AND b.visibility_status='active'
                    AND b.registration_approval_decision_id IS NOT NULL
                    AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')))
              AND NOT EXISTS (SELECT 1 FROM chapter_first_release_events f
                              WHERE f.chapter_id=c.id)
              AND NOT EXISTS (SELECT 1 FROM chapter_encrypted_release_events e
                              WHERE e.chapter_id=c.id)
        )",
    )
    .bind(chapter)
    .bind(version)
    .bind(initial)
    .bind(registration_draft)
    .fetch_one(&mut **tx)
    .await
    .map_err(map_write)?;
    if !eligible {
        return Err(AuthorError::Conflict);
    }
    Ok(())
}

/// Approval may win the race with a still-running S3 upload.
pub(super) async fn enqueue_late_first_release(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    chapter: i64,
    version: i64,
) -> Result<(), AuthorError> {
    crate::repositories::postgres::chapter_outbox::enqueue_chapter_first_release(
        tx, book, chapter, version,
    )
    .await
}

impl PgPaidStorage {
    /// Form admission is not a write authorization: Save locks the Book again.
    pub async fn can_prepare_registration_paid(
        &self,
        actor: i64,
        book: i64,
    ) -> Result<bool, AuthorError> {
        sqlx::query_scalar(
            "SELECT EXISTS (
                SELECT 1 FROM books WHERE id=$1 AND owner_user_id=$2
                  AND visibility='draft' AND registration_requires_review
                  AND registration_approval_decision_id IS NULL
                  AND visibility_status IN ('pending_moderation','hidden')
                  AND lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                  AND NOT admin_hold AND NOT is_deleted
            )",
        )
        .bind(book)
        .bind(actor)
        .fetch_one(&self.pool)
        .await
        .map_err(map_write)
    }

    /// Recognize a completed private ordinary save without allocating another object.
    pub async fn registration_paid_save_ready(
        &self,
        actor: i64,
        book: i64,
        chapter: i64,
        version: i64,
    ) -> Result<bool, AuthorError> {
        sqlx::query_scalar(
            "SELECT EXISTS (
                SELECT 1 FROM books b JOIN chapters c ON c.book_id=b.id
                JOIN chapter_versions v ON v.chapter_id=c.id AND v.id=$4
                JOIN storage_objects o ON o.id=v.storage_object_id
                JOIN chapter_reader_manifests m ON m.chapter_id=c.id
                    AND m.version_id=v.id AND m.storage_object_id=o.id
                WHERE b.id=$1 AND b.owner_user_id=$2 AND b.visibility='draft'
                  AND b.registration_requires_review AND b.registration_approval_decision_id IS NULL
                  AND b.visibility_status IN ('pending_moderation','hidden')
                  AND NOT b.admin_hold AND NOT b.is_deleted
                  AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                  AND c.id=$3 AND c.author_registration_release_pending
                  AND c.visibility='draft' AND c.access_level='paid' AND c.price_amount>0
                  AND NOT c.admin_hold AND NOT c.is_deleted AND c.author_draft_archived_at IS NULL
                  AND v.version_no=c.edit_revision AND v.body_markdown IS NULL
                  AND o.state='attached' AND o.object_kind='chapter' AND o.codec='gzip'
                  AND o.verified_at IS NOT NULL AND o.plaintext_sha256=v.content_sha256
                  AND m.content_sha256=v.content_sha256
                  AND NOT EXISTS (SELECT 1 FROM chapter_publications p WHERE p.chapter_id=c.id)
            )",
        )
        .bind(book)
        .bind(actor)
        .bind(chapter)
        .bind(version)
        .fetch_one(&self.pool)
        .await
        .map_err(map_write)
    }
}
