//! Bounded canonical topic reconciliation. The sitemap candidate set is
//! a discovery source, not a second authority or a reason to withdraw.
use super::{indexnow_queue::UPSERT_PUBLIC, PgSearch, SearchError};
use crate::domain::{
    indexnow::IndexNowScope,
    seo_urls::{CatalogTopic, CatalogTopicKind, TOPIC_FIRST_PAGE_SIZE},
};
use sqlx::{Postgres, Transaction};
use std::collections::BTreeMap;

const PAGE: usize = 32;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TopicRepairReport {
    pub examined: usize,
    pub changed: i64,
    pub withdrawn: i64,
    pub completed_pass: bool,
}

impl PgSearch {
    /// One kind, one bounded keyset page. A stored path remains a candidate
    /// after falling out of the top-1000 sitemap; only a negative live gate
    /// can withdraw it. No arbitrary request URL enters this projection.
    pub async fn indexnow_reconcile_topics(
        &self,
        scope: IndexNowScope,
    ) -> Result<Option<TopicRepairReport>, SearchError> {
        if !scope.topics_enabled() {
            return Ok(None);
        }
        self.require_anonymous_topic_projection()?;
        let kind: Option<String> = sqlx::query_scalar(
            "SELECT topic_kind FROM seo_indexnow_checkpoint WHERE family='topic'",
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        let kind = CatalogTopicKind::parse(kind.as_deref().unwrap_or("genre"))
            .ok_or(SearchError::Unavailable)?;
        let discovered = self.seo_catalog_topics(kind).await?;
        let Some((mut tx, current, after)) = self.lock_indexnow_topics().await? else {
            return Ok(None);
        };
        if current != kind {
            return Ok(None);
        }
        let prefix = format!("/catalog?{}=%", kind.key());
        let known: Vec<String> = sqlx::query_scalar(
            "SELECT path FROM seo_indexnow_urls
             WHERE path LIKE '/catalog?%' AND path LIKE $1 AND path COLLATE \"C\">$2
             ORDER BY path COLLATE \"C\" LIMIT $3",
        )
        .bind(prefix)
        .bind(&after)
        .bind(PAGE as i64)
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        let mut targets = BTreeMap::new();
        for topic in discovered {
            let path = topic.path();
            if path > after {
                targets.insert(path, topic);
            }
        }
        for path in known {
            let topic = CatalogTopic::from_exact_path(&path).ok_or(SearchError::Unavailable)?;
            targets.insert(path, topic);
        }
        let targets: Vec<_> = targets.into_values().take(PAGE).collect();
        let (changed, withdrawn) = project_topics(&mut tx, kind, &targets).await?;
        let finished_kind = targets.len() < PAGE;
        let next_kind = if finished_kind {
            match kind {
                CatalogTopicKind::Genre => CatalogTopicKind::Tag,
                CatalogTopicKind::Tag => CatalogTopicKind::Fandom,
                CatalogTopicKind::Fandom => CatalogTopicKind::Genre,
            }
        } else {
            kind
        };
        let completed = finished_kind && kind == CatalogTopicKind::Fandom;
        let next_path = if finished_kind {
            String::new()
        } else {
            targets.last().ok_or(SearchError::Unavailable)?.path()
        };
        sqlx::query(
            "UPDATE seo_indexnow_checkpoint
             SET topic_kind=$1,after_path=$2,completed_passes=completed_passes+$3
             WHERE family='topic'",
        )
        .bind(next_kind.key())
        .bind(next_path)
        .bind(i64::from(completed))
        .execute(&mut *tx)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        Ok(Some(TopicRepairReport {
            examined: targets.len(),
            changed,
            withdrawn,
            completed_pass: completed,
        }))
    }

    /// Trusted exact-topic producer for committed changes or focused fixtures.
    /// The canonical live gate is checked again inside the projection.
    pub async fn indexnow_reconcile_topic_hint(
        &self,
        scope: IndexNowScope,
        topic: &CatalogTopic,
    ) -> Result<Option<TopicRepairReport>, SearchError> {
        if !scope.topics_enabled() {
            return Ok(None);
        }
        self.require_anonymous_topic_projection()?;
        let Some((mut tx, _, _)) = self.lock_indexnow_topics().await? else {
            return Ok(None);
        };
        let (changed, withdrawn) =
            project_topics(&mut tx, topic.kind(), std::slice::from_ref(topic)).await?;
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        Ok(Some(TopicRepairReport {
            examined: 1,
            changed,
            withdrawn,
            completed_pass: false,
        }))
    }

    fn require_anonymous_topic_projection(&self) -> Result<(), SearchError> {
        if self.viewer_digest.is_some()
            || self.catalog_age.is_some()
            || self.catalog_extra_json.is_some()
        {
            return Err(SearchError::Invalid);
        }
        Ok(())
    }

    async fn lock_indexnow_topics(
        &self,
    ) -> Result<Option<(Transaction<'_, Postgres>, CatalogTopicKind, String)>, SearchError> {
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
            "INSERT INTO seo_indexnow_checkpoint(family) VALUES('topic')
             ON CONFLICT(family) DO NOTHING",
        )
        .execute(&mut *tx)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        let row: Option<(String, String)> = sqlx::query_as(
            "SELECT topic_kind,after_path FROM seo_indexnow_checkpoint
             WHERE family='topic' FOR UPDATE SKIP LOCKED",
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        let Some((kind, after)) = row else {
            return Ok(None);
        };
        let kind = CatalogTopicKind::parse(&kind).ok_or(SearchError::Unavailable)?;
        Ok(Some((tx, kind, after)))
    }
}

async fn project_topics(
    tx: &mut Transaction<'_, Postgres>,
    kind: CatalogTopicKind,
    targets: &[CatalogTopic],
) -> Result<(i64, i64), SearchError> {
    if targets.is_empty() {
        return Ok((0, 0));
    }
    let names: Vec<_> = targets.iter().map(|topic| topic.name()).collect();
    let paths: Vec<_> = targets.iter().map(CatalogTopic::path).collect();
    let column = match kind {
        CatalogTopicKind::Genre => "genres",
        CatalogTopicKind::Tag => "tags",
        CatalogTopicKind::Fandom => "fandoms",
    };
    // First twenty live BASIC cards, same order and publication requirement
    // as seo_catalog_topics and flow_seo_topic_live. Significant visible
    // metadata only. Never hash entire rows, private text or user activity.
    // Include departures: the latest changed card may no longer be present.
    let sql = format!(
        "WITH input AS MATERIALIZED (
             SELECT name,path FROM unnest($1::text[],$2::text[]) t(name,path)
         ), eligible AS MATERIALIZED (
             SELECT i.path,sha256(convert_to(jsonb_build_array(
                  'public-topic-v1',$3,i.name,page.cards)::text,'UTF8')) AS fingerprint,
                  GREATEST(page.modified,d.changed_at) AS modified
             FROM input i
             LEFT JOIN seo_topic_departures d ON d.kind=$3 AND d.name=i.name
             CROSS JOIN LATERAL (
                 SELECT jsonb_agg(card.facts ORDER BY card.id) AS cards,
                        max(card.modified) AS modified
                 FROM (
                    SELECT b.id,jsonb_build_array(b.id,b.title,b.author_name,b.target_language,
                        b.original_title,b.alt_titles,b.original_language,b.project_status,
                        b.catalog_section,left(b.description,1200),char_length(b.description)>1200,
                        b.genres,b.tags,b.fandoms,ch.published_count,
                        extract(epoch FROM clock.cover_changed_at)) AS facts,
                        GREATEST(b.seo_book_metadata_changed_at,clock.toc_changed_at,
                                 clock.cover_changed_at,ch.last_release) AS modified
                    FROM (
                        SELECT b.* FROM books b
                        WHERE b.visibility='public' AND b.visibility_status='active'
                          AND b.access_level='basic' AND b.lifecycle_status<>'pending_deletion'
                          AND NOT b.admin_hold AND NOT b.is_deleted
                          AND b.{column} @> ARRAY[i.name]
                        ORDER BY b.id LIMIT $4
                    ) b
                    LEFT JOIN seo_book_page_clock clock ON clock.book_id=b.id
                    CROSS JOIN LATERAL (
                        SELECT count(*) AS published_count,max(c.reader_released_at) AS last_release
                        FROM chapters c
                        JOIN chapter_publications p ON p.chapter_id=c.id
                        JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
                        WHERE c.book_id=b.id AND public.seo_toc_visible(c)
                    ) ch
                 ) card
             ) page
             WHERE public.flow_seo_topic_live($3,i.name)
         ), changed AS (
             INSERT INTO seo_indexnow_urls(path,public_fingerprint,last_modified_at,pending)
             SELECT e.path,e.fingerprint,CASE WHEN e.modified<=now() THEN e.modified END,
                    (h.path IS NOT NULL OR checkpoint.completed_passes>0
                     OR COALESCE(e.modified>=checkpoint.started_at AND e.modified<=now(),false))
             FROM eligible e LEFT JOIN seo_indexnow_urls h ON h.path=e.path
             CROSS JOIN seo_indexnow_checkpoint checkpoint
             WHERE checkpoint.family='topic' ORDER BY e.path
             {UPSERT_PUBLIC}
             RETURNING path
         ), withdrawn AS (
             UPDATE seo_indexnow_urls state
             SET public_fingerprint=NULL,last_modified_at=NULL,revision=revision+1,
                 pending=true,next_attempt_at=clock_timestamp(),attempts=0,lease_until=NULL
             FROM input i
             WHERE state.path=i.path AND state.public_fingerprint IS NOT NULL
               AND NOT EXISTS(SELECT 1 FROM eligible e WHERE e.path=i.path)
             RETURNING state.path
         )
         SELECT (SELECT count(*) FROM changed),(SELECT count(*) FROM withdrawn)"
    );
    sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(names)
        .bind(paths)
        .bind(kind.key())
        .bind(TOPIC_FIRST_PAGE_SIZE as i64)
        .fetch_one(&mut **tx)
        .await
        .map_err(|_| SearchError::Unavailable)
}
