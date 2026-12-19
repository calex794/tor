//! Additional bounded home reads; reuse the current public/session filter.
use super::{decode_book, PgShowcases};
use crate::domain::{SearchBook, SearchError};

macro_rules! completed_sql {
    ($filter:expr) => {
        concat!(
            "SELECT b.id,b.title,b.target_language,b.author_name,b.genres,b.tags,b.fandoms
             FROM books b
             WHERE b.visibility='public' AND b.visibility_status='active'
               AND b.access_level='basic' AND b.project_status='completed'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND NOT b.admin_hold AND NOT b.is_deleted",
            $filter,
            " ORDER BY b.id DESC LIMIT 24"
        )
    };
}

macro_rules! preview_sql {
    ($filter:expr) => {
        concat!(
            "SELECT b.id FROM books b WHERE b.id=ANY($1::bigint[])
               AND b.visibility='public' AND b.visibility_status='active'
               AND b.access_level='basic'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND NOT b.admin_hold AND NOT b.is_deleted",
            $filter,
            " ORDER BY b.id"
        )
    };
}

impl PgShowcases {
    pub async fn completed_public(&self) -> Result<Vec<SearchBook>, SearchError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| SearchError::Unavailable)?;
        sqlx::query("SET LOCAL statement_timeout='100ms'")
            .execute(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        let rows = match &self.session_digest {
            Some(digest) => {
                sqlx::query(completed_sql!(reader_filter!("$1")))
                    .bind(digest.as_slice())
                    .fetch_all(&mut *tx)
                    .await
            }
            None => sqlx::query(completed_sql!("")).fetch_all(&mut *tx).await,
        }
        .map_err(|_| SearchError::Unavailable)?;
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        rows.into_iter().map(decode_book).collect()
    }

    /// Book previews in a collection/package obey the same live exclusions.
    /// No identity or entitlement data is returned.
    pub async fn home_preview_ids(&self, ids: &[i64]) -> Result<Vec<i64>, SearchError> {
        if ids.len() > 64 || ids.iter().any(|id| *id <= 0) {
            return Err(SearchError::Invalid);
        }
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| SearchError::Unavailable)?;
        sqlx::query("SET LOCAL statement_timeout='100ms'")
            .execute(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        let rows = match &self.session_digest {
            Some(digest) => {
                sqlx::query_scalar(preview_sql!(reader_filter!("$2")))
                    .bind(ids)
                    .bind(digest.as_slice())
                    .fetch_all(&mut *tx)
                    .await
            }
            None => {
                sqlx::query_scalar(preview_sql!(""))
                    .bind(ids)
                    .fetch_all(&mut *tx)
                    .await
            }
        }
        .map_err(|_| SearchError::Unavailable)?;
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        Ok(rows)
    }
}
