//! BOOK-UNIFY: preseal an exact S3-only scheduled edition before approval.
//! Never grant a reader pointer, historical attachment or first release here.
use super::map_write;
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

/// KeepCurrent is also a historical attachment port. Before registration
/// it can only attach the new, unpublished, exact S3-only working edition.
pub(super) async fn require_unreleased_registration_stage(
    tx: &mut Transaction<'_, Postgres>,
    chapter: i64,
    version: i64,
    visibility: &str,
    revision: i64,
    current: Option<i64>,
) -> Result<(), AuthorError> {
    if visibility != "draft" || revision != 1 || current.is_some() {
        return Err(AuthorError::Conflict);
    }
    let eligible: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM chapter_versions v JOIN chapters c ON c.id=v.chapter_id
            WHERE v.chapter_id=$1 AND v.id=$2 AND v.version_no=1
              AND v.body_markdown IS NULL AND NOT c.author_republication_pending
              AND c.author_draft_archived_at IS NULL
              AND NOT EXISTS (SELECT 1 FROM chapter_first_release_events f
                              WHERE f.chapter_id=c.id)
              AND NOT EXISTS (SELECT 1 FROM chapter_encrypted_release_events e
                              WHERE e.chapter_id=c.id)
        )",
    )
    .bind(chapter)
    .bind(version)
    .fetch_one(&mut **tx)
    .await
    .map_err(map_write)?;
    if !eligible {
        return Err(AuthorError::Conflict);
    }
    Ok(())
}
