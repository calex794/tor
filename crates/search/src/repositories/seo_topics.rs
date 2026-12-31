//! Bounded anonymous topic sitemap candidates. No chapter bodies or personal scope.
use super::PgSearch;
use crate::domain::{
    seo_urls::{
        CatalogTopic, CatalogTopicKind, TOPIC_FIRST_PAGE_SIZE, TOPIC_MIN_PUBLISHED_BOOKS,
        TOPIC_SITEMAP_LIMIT,
    },
    SearchError,
};

impl PgSearch {
    pub async fn seo_catalog_topics(
        &self,
        kind: CatalogTopicKind,
    ) -> Result<Vec<CatalogTopic>, SearchError> {
        Ok(self
            .seo_catalog_topic_rows(kind)
            .await?
            .into_iter()
            .map(|(topic, _)| topic)
            .collect())
    }

    pub async fn seo_catalog_topic_rows(
        &self,
        kind: CatalogTopicKind,
    ) -> Result<Vec<(CatalogTopic, Option<i64>)>, SearchError> {
        if self.viewer_digest.is_some()
            || self.catalog_age.is_some()
            || self.catalog_extra_json.is_some()
        {
            return Err(SearchError::Invalid);
        }
        let column = match kind {
            CatalogTopicKind::Genre => "genres",
            CatalogTopicKind::Tag => "tags",
            CatalogTopicKind::Fandom => "fandoms",
        };
        // Same predicates, oldest ordering and page size as the canonical
        // anonymous catalogue. The projection is only a candidate accelerator:
        // visibility and publication are independently verified against live rows.
        // The column comes exclusively from the closed enum; labels stay bound.
        let sql = format!(
            "WITH candidates AS MATERIALIZED (
                 SELECT name FROM public_catalog_facets
                 WHERE kind=$1 AND reference_count >= $2
                 ORDER BY reference_count DESC, name LIMIT $3
             )
             SELECT f.name,
                    CASE WHEN GREATEST(live.modified,d.changed_at)<=now()
                         THEN floor(extract(epoch FROM GREATEST(live.modified,d.changed_at)))::bigint
                    END
             FROM candidates f
             LEFT JOIN seo_topic_departures d ON d.kind=$1 AND d.name=f.name
             CROSS JOIN LATERAL (
                 SELECT count(ch.published) AS published,
                        max(GREATEST(page.seo_book_metadata_changed_at,clock.toc_changed_at,
                                     clock.cover_changed_at,ch.last_release)) AS modified
                 FROM (
                     SELECT b.id,b.seo_book_metadata_changed_at FROM books b
                     WHERE b.visibility='public' AND b.visibility_status='active'
                       AND b.access_level='basic' AND b.lifecycle_status<>'pending_deletion'
                       AND NOT b.admin_hold AND NOT b.is_deleted
                       AND b.{column} @> ARRAY[f.name]
                     ORDER BY b.id LIMIT $4
                 ) page
                 LEFT JOIN seo_book_page_clock clock ON clock.book_id=page.id
                 LEFT JOIN LATERAL (
                     SELECT true AS published,max(c.reader_released_at) AS last_release
                     FROM chapters c
                     JOIN chapter_publications p ON p.chapter_id=c.id
                     JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
                     WHERE c.book_id=page.id AND c.visibility='public' AND NOT c.admin_hold
                       AND NOT c.is_deleted
                       AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
                     HAVING count(*)>0
                 ) ch ON true
             ) live
             WHERE live.published >= $2
             ORDER BY f.name"
        );
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| SearchError::Unavailable)?;
        sqlx::query("SET TRANSACTION READ ONLY")
            .execute(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        sqlx::query("SET LOCAL statement_timeout='3000ms'")
            .execute(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        let names: Vec<(String, Option<i64>)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(kind.key())
            .bind(TOPIC_MIN_PUBLISHED_BOOKS as i64)
            .bind(TOPIC_SITEMAP_LIMIT as i64)
            .bind(TOPIC_FIRST_PAGE_SIZE as i64)
            .fetch_all(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        Ok(names
            .into_iter()
            .filter_map(|(name, epoch)| {
                CatalogTopic::new(kind, &name)
                    .filter(|topic| topic.name() == name)
                    .map(|topic| (topic, epoch))
            })
            .collect())
    }
}
