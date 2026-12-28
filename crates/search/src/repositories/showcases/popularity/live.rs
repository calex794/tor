//! Reapply current basic visibility, free publication and reader exclusions
//! to bounded ranked IDs. The input order is not authority.
use super::super::{decode_book, PgShowcases};
use super::MAX_DAY_CANDIDATES;
use crate::domain::{SearchBook, SearchError};
use crate::services::showcases::MAX_SHOWCASE_SIZE;
use std::{collections::BTreeSet, time::Duration};

macro_rules! ranked_sql {
    ($filter:expr) => {
        concat!(
            "SELECT b.id,b.title,b.target_language,b.author_name,b.genres,b.tags,b.fandoms
             FROM unnest($1::bigint[]) WITH ORDINALITY AS scope(id,ord)
             JOIN books b ON b.id=scope.id
             WHERE b.visibility='public' AND b.visibility_status='active'
               AND b.access_level='basic'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND EXISTS (
                 SELECT 1 FROM chapters c
                 JOIN chapter_publications p ON p.chapter_id=c.id
                 JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
                 WHERE c.book_id=b.id AND c.visibility='public' AND c.access_level='free'
                   AND NOT c.admin_hold AND NOT c.is_deleted
                   AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
               )",
            $filter,
            " ORDER BY scope.ord LIMIT $2"
        )
    };
}

const GUEST_SQL: &str = ranked_sql!("");
const READER_SQL: &str = ranked_sql!(reader_filter!("$3"));

impl PgShowcases {
    /// Internal hydration of a trusted rank; the digest is resolved in SQL.
    /// No aggregate recomputation, campaign weights, or cached metadata.
    pub async fn live_ranked_public(
        &self,
        book_ids: &[u64],
        limit: usize,
    ) -> Result<Vec<SearchBook>, SearchError> {
        if !(1..=MAX_SHOWCASE_SIZE).contains(&limit)
            || i64::try_from(book_ids.len()).map_err(|_| SearchError::Invalid)? > MAX_DAY_CANDIDATES
            || book_ids.contains(&0)
            || book_ids.iter().collect::<BTreeSet<_>>().len() != book_ids.len()
        {
            return Err(SearchError::Invalid);
        }
        if book_ids.is_empty() {
            return Ok(Vec::new());
        }
        let ids = book_ids
            .iter()
            .map(|&id| i64::try_from(id).map_err(|_| SearchError::Invalid))
            .collect::<Result<Vec<_>, _>>()?;
        let sql = if self.session_digest.is_some() {
            READER_SQL
        } else {
            GUEST_SQL
        };
        let query = sqlx::query(sql)
            .bind(ids)
            .bind(i64::try_from(limit).map_err(|_| SearchError::Invalid)?);
        let query = match &self.session_digest {
            Some(digest) => query.bind(digest.as_slice()),
            None => query,
        };
        let rows = tokio::time::timeout(Duration::from_millis(200), query.fetch_all(&self.pool))
            .await
            .map_err(|_| SearchError::Unavailable)?
            .map_err(|_| SearchError::Unavailable)?;
        rows.into_iter().map(decode_book).collect()
    }
}
