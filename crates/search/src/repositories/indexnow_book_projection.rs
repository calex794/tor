//! Bounded public-book metadata and notification projection. No chapter bodies.
use super::{
    indexnow_queue::UPSERT_PUBLIC, indexnow_reconcile::IndexNowRepairReport, seo_public_from,
    PgSearch, SearchError,
};
use crate::domain::indexnow::IndexNowScope;

const PAGE: i64 = 64;
const MAX_ID: i64 = 100_000_000;

// Significant book fields, the actual published TOC change clock and visible
// chapter count. Dynamic votes, impressions, evidence and storage are absent.
pub(super) const BOOK_FINGERPRINT: &str = "sha256(convert_to(jsonb_build_array(
    'public-book-v1',b.id,b.title,b.description,b.author_name,b.target_language,
    b.original_title,b.alt_titles,b.original_language,b.release_year,
    b.catalog_section,b.project_status,b.genres,b.tags,b.fandoms,
    extract(epoch FROM b.seo_book_metadata_changed_at),
    extract(epoch FROM clock.toc_changed_at),extract(epoch FROM clock.cover_changed_at),
    (SELECT count(*) FROM chapters c
     JOIN chapter_publications p ON p.chapter_id=c.id
     JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
     WHERE c.book_id=b.id AND public.seo_toc_visible(c))
)::text,'UTF8'))";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SeoSitemapBook {
    pub id: u64,
    pub last_modified_epoch: Option<i64>,
}

impl PgSearch {
    /// Same live book gate as the old sitemap, with actual change metadata.
    pub async fn seo_public_books_with_lastmod_in_bucket(
        &self,
        bucket: u32,
    ) -> Result<Vec<SeoSitemapBook>, SearchError> {
        if self.viewer_digest.is_some()
            || self.catalog_age.is_some()
            || self.catalog_extra_json.is_some()
            || bucket >= 10_000
        {
            return Err(SearchError::Invalid);
        }
        let start = i64::from(bucket) * 10_000 + 1;
        let end = start + 10_000;
        let sql = format!(
            "SELECT id,CASE WHEN modified BETWEEN to_timestamp(1) AND now()
                           THEN floor(extract(epoch FROM modified))::bigint END
             FROM (SELECT b.id,public.seo_book_lastmod(b.id,b.seo_book_metadata_changed_at)
                         AS modified {} AND b.id >= $1 AND b.id < $2) live ORDER BY id",
            seo_public_from()
        );
        let rows: Vec<(i64, Option<i64>)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(start)
            .bind(end)
            .fetch_all(&self.pool)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        rows.into_iter()
            .map(|(id, last_modified_epoch)| {
                Ok(SeoSitemapBook {
                    id: u64::try_from(id).map_err(|_| SearchError::Unavailable)?,
                    last_modified_epoch,
                })
            })
            .collect()
    }

    /// Atomic progress plus public observations and previously known withdrawals.
    /// No historical mass submission; the authoritative clock identifies new work.
    pub async fn indexnow_reconcile_books(
        &self,
        scope: IndexNowScope,
    ) -> Result<Option<IndexNowRepairReport>, SearchError> {
        if !scope.books_enabled() {
            return Ok(None);
        }
        if self.viewer_digest.is_some()
            || self.catalog_age.is_some()
            || self.catalog_extra_json.is_some()
        {
            return Err(SearchError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| SearchError::Unavailable)?;
        for setting in [
            "SET LOCAL statement_timeout='3s'",
            "SET LOCAL lock_timeout='250ms'",
            "SET LOCAL jit=off",
        ] {
            sqlx::query(setting)
                .execute(&mut *tx)
                .await
                .map_err(|_| SearchError::Unavailable)?;
        }
        sqlx::query(
            "INSERT INTO seo_indexnow_checkpoint(family) VALUES('book')
             ON CONFLICT(family) DO NOTHING",
        )
        .execute(&mut *tx)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        let cursor: Option<(i64, i64)> = sqlx::query_as(
            "SELECT after_id,through_id FROM seo_indexnow_checkpoint
             WHERE family='book' FOR UPDATE SKIP LOCKED",
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        let Some((mut after, mut through)) = cursor else {
            return Ok(None);
        };
        if after == through {
            after = 0;
            through = sqlx::query_scalar(
                "SELECT GREATEST(COALESCE((SELECT MAX(id) FROM books),0),
                    COALESCE((SELECT MAX(numeric_id) FROM seo_indexnow_urls
                              WHERE path LIKE '/books/%'),0))",
            )
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
            if through > MAX_ID {
                return Err(SearchError::Unavailable);
            }
        }
        let next: i64 = sqlx::query_scalar(
            "SELECT CASE WHEN count(*)<$3 THEN $2 ELSE MAX(id) END FROM (
                SELECT id FROM (
                    (SELECT id FROM books WHERE id>$1 AND id<=$2 ORDER BY id LIMIT $3)
                    UNION
                    (SELECT numeric_id AS id FROM seo_indexnow_urls
                     WHERE path LIKE '/books/%' AND numeric_id>$1 AND numeric_id<=$2
                     ORDER BY numeric_id LIMIT $3)
                ) candidates ORDER BY id LIMIT $3
             ) page",
        )
        .bind(after)
        .bind(through)
        .bind(PAGE)
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        let gate = seo_public_from();
        let sql = format!(
            "WITH history AS MATERIALIZED (
                 SELECT path,numeric_id FROM seo_indexnow_urls
                 WHERE path LIKE '/books/%' AND numeric_id>$1 AND numeric_id<=$2
             ), ids AS MATERIALIZED (
                 SELECT b.id {gate} AND b.id>$1 AND b.id<=$2
             ), eligible AS MATERIALIZED (
                 SELECT '/books/'||b.id::text AS path,{BOOK_FINGERPRINT} AS fingerprint,
                        public.seo_book_lastmod(b.id,b.seo_book_metadata_changed_at) AS modified
                 FROM ids JOIN books b ON b.id=ids.id
                 LEFT JOIN seo_book_page_clock clock ON clock.book_id=b.id
             ), changed AS (
                 INSERT INTO seo_indexnow_urls(path,public_fingerprint,last_modified_at,pending)
                 SELECT e.path,e.fingerprint,
                        CASE WHEN e.modified BETWEEN to_timestamp(1) AND now()
                             THEN e.modified END,
                        (h.path IS NOT NULL OR COALESCE(e.modified >=
                            (SELECT started_at FROM seo_indexnow_checkpoint WHERE family='book')
                            AND e.modified<=now(),false))
                 FROM eligible e LEFT JOIN history h ON h.path=e.path
                 WHERE true ORDER BY e.path
                 {UPSERT_PUBLIC}
                 RETURNING path
             ), withdrawn AS (
                 UPDATE seo_indexnow_urls state
                 SET public_fingerprint=NULL,last_modified_at=NULL,revision=revision+1,
                     pending=true,next_attempt_at=clock_timestamp(),attempts=0,lease_until=NULL
                 FROM history h
                 WHERE state.path=h.path AND state.public_fingerprint IS NOT NULL
                   AND NOT EXISTS(SELECT 1 {gate} AND b.id=h.numeric_id)
                 RETURNING state.path
             )
             SELECT (SELECT count(*) FROM changed),(SELECT count(*) FROM withdrawn)"
        );
        let (changed, withdrawn): (i64, i64) = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(after)
            .bind(next)
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        let completed = next == through;
        sqlx::query(
            "UPDATE seo_indexnow_checkpoint
             SET after_id=$1,through_id=$2,completed_passes=completed_passes+$3
             WHERE family='book'",
        )
        .bind(next)
        .bind(through)
        .bind(i64::from(completed))
        .execute(&mut *tx)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        Ok(Some(IndexNowRepairReport {
            after_id: next,
            through_id: through,
            changed,
            withdrawn,
            completed_pass: completed,
        }))
    }
}
