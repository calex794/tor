//! Historical URL lookups are read only, including exact Rulate card IDs.
//! No private-book title or URL is ever returned to a registering user.
use crate::services::authoring::AuthorError;
use sqlx::{Postgres, Transaction};

pub(super) async fn source_url_exists(
    tx: &mut Transaction<'_, Postgres>,
    canonical_urls: &[String],
    excluded_book_id: Option<i64>,
) -> Result<bool, AuthorError> {
    if canonical_urls.is_empty() {
        return Ok(false);
    }
    let found: Option<i64> = sqlx::query_scalar(
        "SELECT b.id FROM books AS b
         WHERE NOT b.is_deleted
           AND ($2::bigint IS NULL OR b.id<>$2)
           AND b.source_url <> ''
           AND regexp_replace(book_registration_normalized_source_url(b.source_url),
               '^https://(tl[.])?rulate[.]ru/book/([1-9][0-9]*)([?].*)?$', 'https://tl.rulate.ru/book/\\2')
               = ANY(ARRAY(SELECT regexp_replace(candidate,
               '^https://(tl[.])?rulate[.]ru/book/([1-9][0-9]*)([?].*)?
         LIMIT 1",
    )
    .bind(canonical_urls)
    .bind(excluded_book_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if found.is_some() {
        return Ok(true);
    }
    let extra: Option<i64> = sqlx::query_scalar(
        "SELECT l.book_id FROM book_registration_links AS l
         JOIN books AS b ON b.id=l.book_id
         WHERE NOT b.is_deleted
           AND ($2::bigint IS NULL OR l.book_id<>$2)
           AND regexp_replace(book_registration_normalized_source_url(l.source_url),
               '^https://(tl[.])?rulate[.]ru/book/([1-9][0-9]*)([?].*)?$', 'https://tl.rulate.ru/book/\\2')
               = ANY($1::text[])
         LIMIT 1",
    )
    .bind(canonical_urls)
    .bind(excluded_book_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    Ok(extra.is_some())
}
, 'https://tl.rulate.ru/book/\\2')
               FROM unnest($1::text[]) AS candidates(candidate)))
         LIMIT 1",
    )
    .bind(canonical_urls)
    .bind(excluded_book_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if found.is_some() {
        return Ok(true);
    }
    let extra: Option<i64> = sqlx::query_scalar(
        "SELECT l.book_id FROM book_registration_links AS l
         JOIN books AS b ON b.id=l.book_id
         WHERE NOT b.is_deleted
           AND ($2::bigint IS NULL OR l.book_id<>$2)
           AND regexp_replace(book_registration_normalized_source_url(l.source_url),
               '^https://(tl[.])?rulate[.]ru/book/([1-9][0-9]*)([?].*)?$', 'https://tl.rulate.ru/book/\\2')
               = ANY(ARRAY(SELECT regexp_replace(candidate,
               '^https://(tl[.])?rulate[.]ru/book/([1-9][0-9]*)([?].*)?
         LIMIT 1",
    )
    .bind(canonical_urls)
    .bind(excluded_book_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    Ok(extra.is_some())
}
, 'https://tl.rulate.ru/book/\\2')
               FROM unnest($1::text[]) AS candidates(candidate)))
         LIMIT 1",
    )
    .bind(canonical_urls)
    .bind(excluded_book_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    Ok(extra.is_some())
}
