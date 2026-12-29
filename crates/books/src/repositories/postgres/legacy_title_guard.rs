//! Check registered and historical titles across translation languages.
//! A legacy book is never rewritten or made public.
use crate::services::authoring::AuthorError;
use sqlx::{Postgres, Transaction};

pub(super) async fn exists(
    tx: &mut Transaction<'_, Postgres>,
    normalized_titles: &[String],
) -> Result<bool, AuthorError> {
    let registered: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM book_registration_titles WHERE normalized_title=ANY($1::text[]) LIMIT 1",
    )
    .bind(normalized_titles)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if registered.is_some() {
        return Ok(true);
    }
    let found: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM books AS b
         WHERE NOT b.is_deleted
           AND book_registration_legacy_title_key(b.title) = ANY($1::text[])
           AND NOT EXISTS (
               SELECT 1 FROM book_registration_titles AS claimed
               WHERE claimed.book_id = b.id
           )
         LIMIT 1",
    )
    .bind(normalized_titles)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if found.is_some() {
        return Ok(true);
    }
    let old_alias: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM books AS b
         WHERE NOT b.is_deleted
           AND (b.original_title <> '' OR cardinality(b.alt_titles) > 0)
           AND book_registration_legacy_alias_keys(b.original_title, b.alt_titles)
               && $1::text[]
           AND NOT EXISTS (
               SELECT 1 FROM book_registration_titles AS claimed
               WHERE claimed.book_id = b.id
           )
         LIMIT 1",
    )
    .bind(normalized_titles)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    Ok(old_alias.is_some())
}
