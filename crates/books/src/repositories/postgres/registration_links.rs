//! Claim all known links for the original book without guessing equivalence
//! between unrelated hosts. No external page loads or private-book disclosure.
use super::source_alias_guard;
use crate::services::{
    authoring::{AuthorError, NewBook},
    book_registration::{normalized_source_url, registration_link_claims},
};
use sqlx::{Postgres, Transaction};

pub(super) type LinkClaims = Vec<(String, String)>;

pub(super) async fn check(
    tx: &mut Transaction<'_, Postgres>,
    book: &NewBook,
) -> Result<LinkClaims, AuthorError> {
    let links = registration_link_claims(book)?;
    if conflicts(tx, &links, None).await? {
        return Err(AuthorError::Conflict);
    }
    Ok(links)
}

// Serialize registration and identity edits across translation languages.
// Keep the existing constraints and historical records intact.
pub(super) async fn lock_identity(tx: &mut Transaction<'_, Postgres>) -> Result<(), AuthorError> {
    sqlx::query("SELECT pg_advisory_xact_lock(5525330, 1112493899)")
        .execute(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
    Ok(())
}

pub(super) async fn conflicts(
    tx: &mut Transaction<'_, Postgres>,
    links: &LinkClaims,
    excluded_book_id: Option<i64>,
) -> Result<bool, AuthorError> {
    if links.is_empty() {
        return Ok(false);
    }
    let identities: Vec<&str> = links.iter().map(|(id, _)| id.as_str()).collect();
    let urls: Vec<&str> = links.iter().map(|(_, url)| url.as_str()).collect();
    let claimed: Option<i64> = sqlx::query_scalar(
        "SELECT book_id FROM book_registration_links
         WHERE ($2::bigint IS NULL OR book_id<>$2)
           AND link_identity=ANY($1::text[]) LIMIT 1",
    )
    .bind(&identities)
    .bind(excluded_book_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if claimed.is_some() {
        return Ok(true);
    }
    let historical: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM books
         WHERE NOT is_deleted AND ($3::bigint IS NULL OR id<>$3)
           AND (source_identity=ANY($1::text[]) OR source_url=ANY($2::text[]))
         LIMIT 1",
    )
    .bind(&identities)
    .bind(&urls)
    .bind(excluded_book_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if historical.is_some() {
        return Ok(true);
    }
    let canonical_urls = links
        .iter()
        .map(|(_, url)| normalized_source_url(url))
        .collect::<Result<Vec<_>, _>>()?;
    source_alias_guard::source_url_exists(tx, &canonical_urls, excluded_book_id).await
}

impl super::PgAuthoring {
    /// Metadata preview can disclose a conflict, never the existing book's data.
    pub async fn registration_source_exists(&self, url: &str) -> Result<bool, AuthorError> {
        let links = crate::services::book_registration::edited_link_claims([url, "", ""])?;
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        conflicts(&mut tx, &links, None).await
    }
}

pub(super) async fn claim(
    tx: &mut Transaction<'_, Postgres>,
    book_id: i64,
    language: &str,
    links: &LinkClaims,
) -> Result<(), AuthorError> {
    for (identity, url) in links {
        let inserted = sqlx::query(
            "INSERT INTO book_registration_links
             (book_id, target_language, link_identity, source_url)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(book_id)
        .bind(language)
        .bind(identity)
        .bind(url)
        .execute(&mut **tx)
        .await;
        match inserted {
            Ok(_) => (),
            Err(sqlx::Error::Database(ref db)) if db.code().as_deref() == Some("23505") => {
                return Err(AuthorError::Conflict);
            }
            Err(_) => return Err(AuthorError::Unavailable),
        }
    }
    Ok(())
}

/// Only the actual Book owner can read the immutable registration outcome.
/// Book visibility/hold are independent operational states, not review results.
/// Reviewer identity, decision timestamp and internal identifiers stay private.
impl super::PgAuthoring {
    pub async fn owner_registration_status(
        &self,
        actor: i64,
        book_id: i64,
    ) -> Result<Option<(String, Option<String>, String, bool)>, AuthorError> {
        use sqlx::Row;
        if actor <= 0 || book_id <= 0 {
            return Ok(None);
        }
        let row = sqlx::query(
            "SELECT CASE
                 WHEN b.registration_approval_decision_id IS NOT NULL THEN 'approved'
                 WHEN b.visibility_status='pending_moderation' AND b.registration_requires_review
                    THEN 'pending'
                 WHEN d.outcome IN ('approved','rejected') THEN d.outcome
                 WHEN b.registration_requires_review THEN 'pending'
                 ELSE 'not_required'
               END AS registration_outcome,
               CASE WHEN b.registration_approval_decision_id IS NULL
                         AND d.outcome='rejected' THEN d.reason ELSE NULL END
                   AS rejection_reason,
               b.visibility_status,b.admin_hold
             FROM books b
             LEFT JOIN LATERAL (
                 SELECT outcome,reason FROM book_registration_decisions
                 WHERE book_id=b.id ORDER BY id DESC LIMIT 1
             ) d ON TRUE
             WHERE b.id=$1 AND b.owner_user_id=$2 AND NOT b.is_deleted",
        )
        .bind(book_id)
        .bind(actor)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        row.map(|row| {
            Ok((
                row.try_get("registration_outcome")
                    .map_err(|_| AuthorError::Unavailable)?,
                row.try_get("rejection_reason")
                    .map_err(|_| AuthorError::Unavailable)?,
                row.try_get("visibility_status")
                    .map_err(|_| AuthorError::Unavailable)?,
                row.try_get("admin_hold")
                    .map_err(|_| AuthorError::Unavailable)?,
            ))
        })
        .transpose()
    }
}
