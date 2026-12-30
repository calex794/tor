//! S020: atomic active-book-member editing of book titles and their duplicate claims.
//! Published editions and private drafts keep their source identity and reader rights.
use super::{book_description::description_fingerprint, PgAuthoring};
use crate::services::{
    authoring::{normalize_book_description, AuthorError},
    book_registration::normalized_title,
};
use sqlx::Row;

pub struct OwnedBookTitles {
    pub title: String,
    pub original_title: String,
    pub alternatives: Vec<String>,
    pub revision: i64,
}

pub fn checked_titles(
    title: &str,
    original_title: &str,
    alternatives: [&str; 3],
) -> Result<(String, String, Vec<String>, Vec<String>), AuthorError> {
    let title = title.trim();
    let original = original_title.trim();
    if title.is_empty()
        || title.chars().count() > 200
        || title.chars().any(char::is_control)
        || original.chars().count() > 200
        || original.chars().any(char::is_control)
    {
        return Err(AuthorError::Invalid);
    }
    let mut alts = Vec::new();
    for raw in alternatives {
        let clean = raw.trim();
        if clean.is_empty() {
            continue;
        }
        if clean.chars().count() > 200 || clean.chars().any(char::is_control) {
            return Err(AuthorError::Invalid);
        }
        if !alts.iter().any(|prior: &String| prior == clean) {
            alts.push(clean.to_owned());
        }
    }
    let mut claims = Vec::new();
    for value in std::iter::once(title)
        .chain(std::iter::once(original))
        .chain(alts.iter().map(String::as_str))
    {
        if value.is_empty() {
            continue;
        }
        let claim = normalized_title(value);
        if claim.is_empty() || claim.chars().count() > 200 {
            return Err(AuthorError::Invalid);
        }
        if !claims.contains(&claim) {
            claims.push(claim);
        }
    }
    Ok((title.to_owned(), original.to_owned(), alts, claims))
}

impl PgAuthoring {
    pub async fn owned_book_titles(
        &self,
        actor: i64,
        book_id: i64,
    ) -> Result<Option<OwnedBookTitles>, AuthorError> {
        if actor <= 0 || book_id <= 0 {
            return Ok(None);
        }
        let row = sqlx::query(
            "SELECT b.title,b.original_title,b.alt_titles,b.title_metadata_revision
               FROM books b WHERE b.id=$1 AND NOT b.is_deleted AND NOT b.admin_hold
                 AND EXISTS (
                   SELECT 1 FROM book_members m WHERE m.book_id=b.id
                     AND m.user_id=$2 AND m.is_active
                     AND (m.role IN ('translator','moderator')
                          OR (m.role='owner' AND b.owner_user_id=$2))
                 )",
        )
        .bind(book_id)
        .bind(actor)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        row.map(|row| {
            Ok(OwnedBookTitles {
                title: row.try_get("title").map_err(|_| AuthorError::Unavailable)?,
                original_title: row
                    .try_get("original_title")
                    .map_err(|_| AuthorError::Unavailable)?,
                alternatives: row
                    .try_get("alt_titles")
                    .map_err(|_| AuthorError::Unavailable)?,
                revision: row
                    .try_get("title_metadata_revision")
                    .map_err(|_| AuthorError::Unavailable)?,
            })
        })
        .transpose()
    }

    pub async fn update_book_titles(
        &self,
        actor: i64,
        book_id: i64,
        expected_revision: i64,
        title: &str,
        original: &str,
        alternatives: [&str; 3],
    ) -> Result<i64, AuthorError> {
        self.update_main_inner(
            actor,
            book_id,
            expected_revision,
            (title, original, alternatives),
            None,
        )
        .await
    }

    /// S020: one save for names and description; the fingerprint also detects
    /// concurrent writes through the original description-only endpoint.
    pub async fn update_book_main_properties(
        &self,
        actor: i64,
        book_id: i64,
        expected_revision: i64,
        names: (&str, &str, [&str; 3]),
        description: (&str, &str),
    ) -> Result<i64, AuthorError> {
        self.update_main_inner(actor, book_id, expected_revision, names, Some(description))
            .await
    }

    async fn update_main_inner(
        &self,
        actor: i64,
        book_id: i64,
        expected_revision: i64,
        names: (&str, &str, [&str; 3]),
        description: Option<(&str, &str)>,
    ) -> Result<i64, AuthorError> {
        if actor <= 0 || book_id <= 0 {
            return Err(AuthorError::Missing);
        }
        if expected_revision <= 0 {
            return Err(AuthorError::Invalid);
        }
        let (title, original, alternatives, claims) = checked_titles(names.0, names.1, names.2)?;
        let description = description
            .map(|(expected, raw)| {
                if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(AuthorError::Invalid);
                }
                Ok((expected, normalize_book_description(raw)?))
            })
            .transpose()?;
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        super::registration_links::lock_identity(&mut tx).await?;
        let book = sqlx::query(
            "SELECT b.target_language,b.title_metadata_revision,b.title,
                    b.original_title,b.alt_titles,b.description
             FROM books b WHERE b.id=$1
               AND NOT b.is_deleted AND NOT b.admin_hold FOR UPDATE OF b",
        )
        .bind(book_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Missing)?;
        super::book_related::lock_manageable_member(&mut tx, actor, book_id).await?;
        let language: String = book
            .try_get("target_language")
            .map_err(|_| AuthorError::Unavailable)?;
        let revision: i64 = book
            .try_get("title_metadata_revision")
            .map_err(|_| AuthorError::Unavailable)?;
        if revision != expected_revision {
            return Err(AuthorError::Conflict);
        }

        if let Some((expected, value)) = &description {
            let stored: String = book
                .try_get("description")
                .map_err(|_| AuthorError::Unavailable)?;
            if description_fingerprint(&stored) != *expected {
                return Err(AuthorError::Conflict);
            }
            if &stored != value {
                sqlx::query("UPDATE books SET description=$2 WHERE id=$1")
                    .bind(book_id)
                    .bind(value)
                    .execute(&mut *tx)
                    .await
                    .map_err(|_| AuthorError::Unavailable)?;
            }
            let prior: String = book
                .try_get("title")
                .map_err(|_| AuthorError::Unavailable)?;
            let prior_original: String = book
                .try_get("original_title")
                .map_err(|_| AuthorError::Unavailable)?;
            let prior_alts: Vec<String> = book
                .try_get("alt_titles")
                .map_err(|_| AuthorError::Unavailable)?;
            if prior == title && prior_original == original && prior_alts == alternatives {
                tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
                return Ok(revision);
            }
        }

        // Registered aliases of other books, including private drafts, must
        // reject duplicate names without revealing the conflicting book.
        let registered: Option<i64> = sqlx::query_scalar(
            "SELECT book_id FROM book_registration_titles
             WHERE book_id<>$1
               AND normalized_title=ANY($2::text[]) LIMIT 1",
        )
        .bind(book_id)
        .bind(&claims)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if registered.is_some() {
            return Err(AuthorError::Conflict);
        }

        // Historical rows may have no alias claims. Check each original and
        // alternative name with the existing indexed normalization helpers.
        let legacy: Option<i64> = sqlx::query_scalar(
            "SELECT b.id FROM books AS b
             WHERE b.id<>$1 AND NOT b.is_deleted
               AND NOT EXISTS (
                 SELECT 1 FROM book_registration_titles AS c WHERE c.book_id=b.id
               )
               AND (
                 book_registration_legacy_title_key(b.title)=ANY($2::text[])
                 OR book_registration_legacy_alias_keys(b.original_title,b.alt_titles)
                      && $2::text[]
               )
             LIMIT 1",
        )
        .bind(book_id)
        .bind(&claims)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if legacy.is_some() {
            return Err(AuthorError::Conflict);
        }

        let new_revision = revision.checked_add(1).ok_or(AuthorError::Unavailable)?;
        sqlx::query(
            "UPDATE books SET title=$2, original_title=$3, alt_titles=$4,
             title_metadata_revision=$5 WHERE id=$1",
        )
        .bind(book_id)
        .bind(&title)
        .bind(&original)
        .bind(&alternatives)
        .bind(new_revision)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        sqlx::query("DELETE FROM book_registration_titles WHERE book_id=$1")
            .bind(book_id)
            .execute(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        for normalized in &claims {
            let result = sqlx::query(
                "INSERT INTO book_registration_titles(book_id,target_language,normalized_title)
                 VALUES($1,$2,$3)",
            )
            .bind(book_id)
            .bind(&language)
            .bind(normalized)
            .execute(&mut *tx)
            .await;
            match result {
                Ok(_) => (),
                Err(sqlx::Error::Database(ref db)) if db.code().as_deref() == Some("23505") => {
                    return Err(AuthorError::Conflict)
                }
                Err(_) => return Err(AuthorError::Unavailable),
            }
        }
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(new_revision)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn s020_chinese_english_aliases_are_part_of_same_claim_set() {
        let (_, _, alts, claims) = checked_titles(
            "Путь бессмертного",
            "修仙之路",
            ["The Path to Immortality", "", ""],
        )
        .unwrap();
        assert_eq!(alts, ["The Path to Immortality"]);
        assert_eq!(
            claims,
            ["путь бессмертного", "修仙之路", "the path to immortality"]
        );
        assert!(checked_titles(" ", "", ["", "", ""]).is_err());
        assert!(checked_titles("Book", "", ["<escape>", "", ""]).is_ok());
        assert!(checked_titles("Book", "", ["\u{0000}", "", ""]).is_err());
    }
}
