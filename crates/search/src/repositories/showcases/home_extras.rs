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

/// Metadata for already selected homepage cards. No private account fields
/// and no age grant are returned.
#[derive(Clone, Debug)]
pub struct HomeCardMeta {
    pub book_id: u64,
    pub age: Option<u8>,
    pub public_name: Option<String>,
    pub translator: bool,
}

impl PgShowcases {
    pub async fn home_card_metadata(
        &self,
        ids: &[i64],
    ) -> Result<Vec<HomeCardMeta>, SearchError> {
        if ids.len() > 160 || ids.iter().any(|id| *id <= 0) {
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
        type Row = (i64, String, Option<String>, Option<String>);
        let rows: Vec<Row> = sqlx::query_as(
            "WITH viewer AS MATERIALIZED (
               SELECT u.id,u.adult_enabled FROM sessions s
               JOIN users u ON u.id=s.user_id AND u.account_state='active'
               WHERE s.token_hash=$2::bytea AND s.revoked_at IS NULL AND s.expires_at>now()
             )
             SELECT b.id,b.access_level,m.display_name,m.role
             FROM books b
             LEFT JOIN LATERAL (
               SELECT u.display_name,bm.role FROM book_members bm
               JOIN users u ON u.id=bm.user_id AND u.account_state='active'
               WHERE bm.book_id=b.id AND bm.is_active
                 AND (bm.role='translator' OR (bm.role='owner' AND bm.user_id=b.owner_user_id))
               ORDER BY CASE WHEN bm.role='translator' THEN 0 ELSE 1 END,bm.user_id
               LIMIT 1
             ) m ON true
             WHERE b.id=ANY($1::bigint[])
               AND b.visibility='public' AND b.visibility_status='active'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND (
                 b.access_level='basic'
                 OR (b.access_level='adult' AND EXISTS (
                   SELECT 1 FROM viewer WHERE adult_enabled
                 ))
                 OR (b.access_level='pro_adult' AND EXISTS (
                   SELECT 1 FROM viewer JOIN user_level_grants g ON g.user_id=viewer.id
                   WHERE g.level='pro_adult' AND g.is_active
                 ))
               )
             ORDER BY b.id",
        )
        .bind(ids)
        .bind(self.session_digest.as_ref().map(|digest| digest.as_slice()))
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        rows.into_iter()
            .map(|(id, level, public_name, role)| {
                let age = match level.as_str() {
                    "basic" => None,
                    "adult" => Some(18),
                    "pro_adult" => Some(21),
                    _ => return Err(SearchError::Unavailable),
                };
                Ok(HomeCardMeta {
                    book_id: u64::try_from(id).map_err(|_| SearchError::Unavailable)?,
                    age,
                    public_name,
                    translator: role.as_deref() == Some("translator"),
                })
            })
            .collect()
    }
}
