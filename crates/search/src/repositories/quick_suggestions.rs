//! SEARCH-V2.1: indexed, bounded prefix and title-alias suggestions.
use super::{catalog::scoped_sql, PgSearch};
use crate::domain::SearchError;
use sqlx::Row;
use std::time::Duration;
use tokio::sync::Semaphore;

const LIMIT: i64 = 8;
static PERMITS: Semaphore = Semaphore::const_new(4);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuickSuggestion {
    pub id: u64,
    pub title: String,
    pub original_title: Option<String>,
    pub matched_alias: Option<String>,
    pub author_name: String,
    pub access_level: String,
}

// The title/author vector is the existing catalogue FTS index expression.
// Lexemes are produced by PostgreSQL, quoted, then marked as prefixes.
// The alias expression is the existing S019 registration trigram index.
// Only literal substrings with a >=3-character word enable that branch.
const SQL: &str = "
    SELECT id,title,original_title,alt_titles,author_name,access_level
    FROM books
    WHERE visibility='public' AND visibility_status='active'
      AND access_level='basic' AND lifecycle_status<>'pending_deletion'
      AND NOT admin_hold AND NOT is_deleted
      AND (
        (to_tsvector('simple'::regconfig, translate(lower(normalize(title, NFKC)), 'ё', 'е')) ||
         to_tsvector('simple'::regconfig, translate(lower(normalize(author_name, NFKC)), 'ё', 'е')))
        @@ COALESCE((
            SELECT string_agg(quote_literal(lexeme) || ':*', ' & ')
            FROM unnest(tsvector_to_array(to_tsvector('simple'::regconfig,
                translate(lower(normalize($1::text, NFKC)), 'ё', 'е')))) AS terms(lexeme)
        ), '')::tsquery
        OR ($2::text IS NOT NULL AND
            book_registration_public_title_text(title,original_title,alt_titles)
              LIKE $2 ESCAPE '!')
      )
    ORDER BY CASE
        WHEN translate(lower(normalize(title, NFKC)), 'ё', 'е') =
             translate(lower(normalize($1::text, NFKC)), 'ё', 'е') THEN 0
        WHEN starts_with(translate(lower(normalize(title, NFKC)), 'ё', 'е'),
                         translate(lower(normalize($1::text, NFKC)), 'ё', 'е')) THEN 1
        ELSE 2 END,
        id ASC
    LIMIT 8";

fn normalized(value: &str) -> String {
    value.to_lowercase().replace('ё', "е")
}

fn alias_pattern(term: &str) -> Option<String> {
    if !term
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word.chars().count() >= 3)
    {
        return None;
    }
    let literal = normalized(term)
        .replace('!', "!!")
        .replace('%', "!%")
        .replace('_', "!_");
    Some(format!("%{literal}%"))
}

impl PgSearch {
    /// Only a live session digest can reveal a restricted title. A short query
    /// does not enable an unselective trigram substring scan. The shared
    /// process-wide try-acquire cap is separate from the normal reader pool.
    pub async fn quick_suggestions(
        &self,
        raw: &str,
    ) -> Result<Vec<QuickSuggestion>, SearchError> {
        let term = raw.trim();
        if raw.chars().any(char::is_control) || term.chars().count() > 80 {
            return Err(SearchError::Invalid);
        }
        if term.chars().count() < 2 {
            return Ok(Vec::new());
        }
        let _permit = PERMITS.try_acquire().map_err(|_| SearchError::Unavailable)?;
        tokio::time::timeout(Duration::from_millis(350), self.read_quick_suggestions(term))
            .await
            .map_err(|_| SearchError::Unavailable)?
    }

    async fn read_quick_suggestions(
        &self,
        term: &str,
    ) -> Result<Vec<QuickSuggestion>, SearchError> {
        let pattern = alias_pattern(term);
        let needle = normalized(term);
        let sql = scoped_sql(SQL, self.viewer_digest.as_ref(), 3);
        let mut tx = self
            .pool
            .begin_with(
                "BEGIN READ ONLY;
                 SET LOCAL statement_timeout='200ms';
                 SET LOCAL lock_timeout='25ms'",
            )
            .await
            .map_err(|_| SearchError::Unavailable)?;
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.into_owned()))
            .bind(term)
            .bind(pattern.as_deref());
        if let Some(digest) = self.viewer_digest.as_ref() {
            query = query.bind(digest.as_slice());
        }
        let rows = query
            .fetch_all(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        if rows.len() > LIMIT as usize {
            return Err(SearchError::Unavailable);
        }
        rows.into_iter()
            .map(|row| {
                let id: i64 = row.try_get("id").map_err(|_| SearchError::Unavailable)?;
                let title: String = row.try_get("title").map_err(|_| SearchError::Unavailable)?;
                let original: Option<String> = row
                    .try_get("original_title")
                    .map_err(|_| SearchError::Unavailable)?;
                let aliases: Option<Vec<String>> = row
                    .try_get("alt_titles")
                    .map_err(|_| SearchError::Unavailable)?;
                let matched_alias = aliases.unwrap_or_default().into_iter().find(|alias| {
                    !alias.trim().is_empty()
                        && alias != &title
                        && original.as_ref() != Some(alias)
                        && normalized(alias).contains(&needle)
                });
                Ok(QuickSuggestion {
                    id: u64::try_from(id).map_err(|_| SearchError::Unavailable)?,
                    title,
                    original_title: original.filter(|s| !s.trim().is_empty()),
                    matched_alias,
                    author_name: row
                        .try_get("author_name")
                        .map_err(|_| SearchError::Unavailable)?,
                    access_level: row
                        .try_get("access_level")
                        .map_err(|_| SearchError::Unavailable)?,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_terms_do_not_trigger_wide_trigram_scans() {
        for raw in ["яб", "x", "%%%", "a b c"] {
            assert_eq!(alias_pattern(raw), None);
        }
        assert_eq!(alias_pattern("Ёлк"), Some("%елк%".to_owned()));
        assert_eq!(alias_pattern("abc%!_"), Some("%abc!%!!!_%".to_owned()));
    }
}
