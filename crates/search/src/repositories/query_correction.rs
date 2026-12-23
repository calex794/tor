//! Small, optional query correction. No vocabulary or external search service.
use super::{catalog::scoped_sql, PgSearch};
use crate::domain::SearchError;
use std::time::Duration;

// Only used after an ordinary submitted search returned no matches.
// The S019 title index supports this word-similarity operator.
const FUZZY_SQL: &str = "
    SELECT title FROM books
    WHERE visibility='public' AND visibility_status='active'
      AND access_level='basic' AND lifecycle_status<>'pending_deletion'
      AND NOT admin_hold AND NOT is_deleted
      AND $1::text <% book_registration_public_title_text(title,original_title,alt_titles)
    ORDER BY word_similarity($1::text,
        book_registration_public_title_text(title,original_title,alt_titles)) DESC,id ASC
    LIMIT 1";

/// Swap a single Russian/English keyboard layout, never mixed-language names.
pub(super) fn alternate_layout(term: &str) -> Option<String> {
    const EN: &str = "`qwertyuiop[]asdfghjkl;'zxcvbnm,.";
    const RU: &str = "ёйцукенгшщзхъфывапролджэячсмитьбю";
    let lower = term.to_lowercase();
    let latin = lower.chars().filter(char::is_ascii_alphabetic).count();
    let russian = lower
        .chars()
        .filter(|c| matches!(c, 'а'..='я' | 'ё'))
        .count();
    if lower.chars().filter(|c| c.is_alphabetic()).count() != latin + russian {
        return None;
    }
    let (from, to) = match (latin, russian) {
        (3.., 0) => (EN, RU),
        (0, 3..) => (RU, EN),
        _ => return None,
    };
    let corrected = lower
        .chars()
        .map(|c| {
            from.chars()
                .position(|key| key == c)
                .and_then(|index| to.chars().nth(index))
                .unwrap_or(c)
        })
        .collect::<String>();
    (corrected != lower).then_some(corrected)
}

impl PgSearch {
    /// Called only on an empty first-page result without facets. A suggestion
    /// is an explicit user choice, not a silent rewriting of the search URL.
    pub async fn suggest_query_correction(&self, raw: &str) -> Option<String> {
        let term = raw.trim();
        if !(3..=80).contains(&term.chars().count()) || term.chars().any(char::is_control) {
            return None;
        }
        if let Some(alternate) = alternate_layout(term)
            && self
                .quick_suggestions(&alternate)
                .await
                .is_ok_and(|items| !items.is_empty())
        {
            return Some(alternate);
        }
        // Do not run similarity for punctuation-only or two-letter terms.
        if !term
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| word.chars().count() >= 3)
        {
            return None;
        }
        tokio::time::timeout(Duration::from_millis(250), self.fuzzy_title(term))
            .await
            .ok()
            .and_then(Result::ok)
            .flatten()
            .filter(|title| title != term && title.chars().count() <= 80)
    }

    async fn fuzzy_title(&self, term: &str) -> Result<Option<String>, SearchError> {
        // Share the quick-search concurrency cap; correction is optional.
        let _permit = super::quick_suggestions::PERMITS
            .try_acquire()
            .map_err(|_| SearchError::Unavailable)?;
        let mut tx = self
            .pool
            .begin_with(
                "BEGIN READ ONLY;
                 SET LOCAL statement_timeout='150ms';
                 SET LOCAL lock_timeout='25ms'",
            )
            .await
            .map_err(|_| SearchError::Unavailable)?;
        let sql = scoped_sql(FUZZY_SQL, self.viewer_digest.as_ref(), 2);
        let mut query = sqlx::query_scalar(sqlx::AssertSqlSafe(sql.into_owned()))
            .bind(term.to_lowercase().replace('ё', "е"));
        if let Some(digest) = self.viewer_digest.as_ref() {
            query = query.bind(digest.as_slice());
        }
        let title: Option<String> = query
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        Ok(title)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_correction_is_bidirectional_and_does_not_change_mixed_names() {
        assert_eq!(alternate_layout("vfhdtk"), Some("марвел".to_owned()));
        assert_eq!(alternate_layout("ьфкмуд"), Some("marvel".to_owned()));
        assert_eq!(alternate_layout("Marvel Марвел"), None);
        assert_eq!(alternate_layout("书名 marvel"), None);
        assert_eq!(alternate_layout("ab"), None);
    }
}
