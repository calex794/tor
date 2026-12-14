//! One snapshot, two disjoint pools, one allocator. No financial candidates.
use super::{limits, visibility::VISIBLE_CTE, PgEditorial};
use crate::domain::editorial::{EditorialCard, EditorialError, HomeCard, Viewer};
use crate::domain::home_allocation::MAX_CANDIDATES;
use crate::domain::home_mix::{allocate, Candidate, Policy, Source};
use crate::domain::home_pacing::{CampaignTarget, PacingSnapshot};
use crate::services::home::HomeShelfStore;
use async_trait::async_trait;
use sqlx::{Postgres, Row, Transaction};
use tor_contracts::exposure::PromotionSlot;

pub(super) const EDITORIAL_POOL_LIMIT: i64 = 256;
// The minimum exploration budget is 256 - 64 = 192 candidates.
const WALK_STRIDE: i64 = 192;

#[async_trait]
impl HomeShelfStore for PgEditorial {
    async fn home_cards(&self, viewer: Option<&Viewer>) -> Result<Vec<HomeCard>, EditorialError> {
        self.home_cards_with_pacing(viewer, None).await
    }

    async fn home_pacing_targets(&self) -> Result<Vec<CampaignTarget>, EditorialError> {
        super::pacing::targets(self).await
    }

    async fn home_cards_with_pacing(
        &self,
        viewer: Option<&Viewer>,
        pacing: Option<&PacingSnapshot>,
    ) -> Result<Vec<HomeCard>, EditorialError> {
        if viewer.is_some_and(|viewer| viewer.user_id <= 0) {
            return Err(EditorialError::Invalid);
        }
        let rows = if let Some(cache) = &self.home_rank {
            let mut selected = cache.rows(&self.pool, viewer).await;
            if selected.is_err() && cache.wait_for_refresh().await {
                selected = cache.rows(&self.pool, viewer).await;
            }
            match selected {
                Ok(rows) => {
                    eprintln!("HOME_RANK_LOAD_PATH hit");
                    rows
                }
                Err(_) => {
                    let Some(permit) = cache.fallback_permit() else {
                        eprintln!("HOME_RANK_LOAD_PATH rejected");
                        return Err(EditorialError::Unavailable);
                    };
                    eprintln!("HOME_RANK_LOAD_PATH fallback");
                    // The single permit belongs to the task, not the HTTP
                    // caller. A cancelled request cannot release it while
                    // the expensive SQL query is still executing.
                    let store = self.clone();
                    let viewer = viewer.cloned();
                    tokio::spawn(async move {
                        let _permit = permit;
                        store.sql_home_rows(viewer.as_ref()).await
                    })
                    .await
                    .map_err(|_| EditorialError::Unavailable)??
                }
            }
        } else {
            self.sql_home_rows(viewer).await?
        };
        cards_from_rows(rows, pacing)
    }
}

pub(super) fn cards_from_rows(
    rows: Vec<sqlx::postgres::PgRow>,
    pacing: Option<&PacingSnapshot>,
) -> Result<Vec<HomeCard>, EditorialError> {
    if rows.len() > MAX_CANDIDATES {
        return Err(EditorialError::Unavailable);
    }
    let Some(first) = rows.first() else {
        return Ok(Vec::new());
    };
    let bucket: i64 = first.try_get("bucket")?;
    let now_epoch: i64 = first.try_get("now_epoch")?;
    let mut candidates = Vec::with_capacity(rows.len());
    let mut cards = Vec::with_capacity(rows.len());
    for row in rows {
        let book_id: i64 = row.try_get("book_id")?;
        let title: String = row.try_get("title")?;
        let owner_user_id: Option<i64> = row.try_get("owner_user_id")?;
        let campaign: Option<i64> = row.try_get("campaign_id")?;
        let revision: Option<i64> = row.try_get("revision")?;
        let priority: Option<i16> = row.try_get("priority")?;
        let (source, weight, card) = match (campaign, revision, priority) {
            (Some(campaign_id), Some(revision), Some(priority))
                if campaign_id > 0 && revision > 0 && (0..=100).contains(&priority) =>
            {
                let base = u32::try_from(priority).map_err(|_| EditorialError::Unavailable)? + 1;
                let target: Option<i64> = row.try_get("daily_view_target")?;
                let weight = match (pacing, target) {
                    (Some(snapshot), Some(daily_views))
                        if row.try_get::<bool, _>("pacing_eligible")? && daily_views > 0 =>
                    {
                        snapshot.weight(
                            base,
                            CampaignTarget {
                                campaign_id,
                                book_id,
                                revision,
                                daily_views: u64::try_from(daily_views)
                                    .map_err(|_| EditorialError::Unavailable)?,
                            },
                            now_epoch,
                        )
                    }
                    _ => base,
                };
                (
                    Source::Editorial,
                    weight,
                    HomeCard::Editorial(EditorialCard {
                        campaign_id,
                        revision,
                        book_id,
                        title,
                        slot: PromotionSlot::HomePromoStrip,
                    }),
                )
            }
            (None, None, None) => (Source::Organic, 1, HomeCard::Organic { book_id, title }),
            _ => return Err(EditorialError::Unavailable),
        };
        candidates.push(Candidate {
            book_id,
            owner_user_id,
            source,
            weight,
        });
        cards.push(card);
    }
    let allocation = allocate(&candidates, Policy::mixed_preview(), bucket)
        .map_err(|_| EditorialError::Unavailable)?;
    let selected = allocation
        .indices
        .into_iter()
        .map(|index| cards[index].clone())
        .collect();
    Ok(selected)
}

impl PgEditorial {
    pub(super) async fn sql_home_rows(
        &self,
        viewer: Option<&Viewer>,
    ) -> Result<Vec<sqlx::postgres::PgRow>, EditorialError> {
        let mut tx = self.pool.begin().await?;
        limits(&mut tx, true).await?;
        let rows = Self::sql_home_rows_in(&mut tx, viewer).await?;
        // The entire candidate snapshot is owned; no DB checkout during allocation.
        tx.commit().await?;
        Ok(rows)
    }

    pub(super) async fn sql_home_rows_in(
        tx: &mut Transaction<'_, Postgres>,
        viewer: Option<&Viewer>,
    ) -> Result<Vec<sqlx::postgres::PgRow>, EditorialError> {
        // Active assignments are classified exclusively as editorial before
        // applying either pool limit. Do not silently relabel overflow as organic.
        // Return at most MAX_CANDIDATES total. The unused editorial budget
        // goes to organic candidates; reserve at most one quarter for recent
        // books and sweep the full positive ID range with a rotating cursor.
        let sql = format!(
            "{VISIBLE_CTE},
             live_campaigns AS MATERIALIZED (
               SELECT DISTINCT ON(c.book_id) c.book_id,c.id AS campaign_id,
                      c.revision,c.priority,c.daily_view_target,
                      c.starts_at<=to_timestamp((floor((extract(epoch FROM now())-900)/3600)*3600-86400)::double precision)
                      AND c.updated_at<=to_timestamp((floor((extract(epoch FROM now())-900)/3600)*3600-86400)::double precision)
                        AS pacing_eligible
               FROM editorial_campaigns c
               WHERE c.slot='home_promo_strip' AND c.status='active'
                 AND c.starts_at<=now() AND c.ends_at>now()
               ORDER BY c.book_id,c.priority DESC,c.id
             ), active AS MATERIALIZED (
               SELECT c.book_id,b.title,b.owner_user_id,c.campaign_id,c.revision,c.priority,
                      c.daily_view_target,c.pacing_eligible
               FROM live_campaigns c
               JOIN LATERAL (
                 SELECT b.title,b.owner_user_id FROM visible b
                 WHERE b.id=c.book_id OFFSET 0
               ) b ON true
             ), ranked AS (
               SELECT active.*,row_number() OVER(ORDER BY campaign_id)-1 AS position,
                      count(*) OVER() AS pool_size
               FROM active
             ), editorial_pool AS (
               SELECT book_id,title,owner_user_id,campaign_id,revision,priority,
                      daily_view_target,pacing_eligible
               FROM ranked
               ORDER BY mod(position+pool_size-mod(
                 floor(extract(epoch FROM now())/300)::bigint*$3::bigint,pool_size),pool_size),
                 campaign_id
               LIMIT $3
             ), budget AS (
               SELECT $4::bigint-count(*) AS slots FROM editorial_pool
             ), eligible_organic AS NOT MATERIALIZED (
               SELECT b.id,b.title,b.owner_user_id,b.created_at
               FROM visible b
               WHERE b.id>0 AND NOT EXISTS(SELECT 1 FROM active a WHERE a.book_id=b.id)
             ), recent AS MATERIALIZED (
               SELECT id,title,owner_user_id FROM eligible_organic
               ORDER BY created_at DESC,id DESC
               LIMIT (SELECT slots/4 FROM budget)
             ), bounds AS (
               SELECT
                 (SELECT id FROM books WHERE id>0 AND visibility='public'
                    AND visibility_status='active' AND NOT admin_hold AND NOT is_deleted
                    ORDER BY id LIMIT 1) AS lo,
                 (SELECT id FROM books WHERE id>0 AND visibility='public'
                    AND visibility_status='active' AND NOT admin_hold AND NOT is_deleted
                    ORDER BY id DESC LIMIT 1) AS hi
             ), pivot AS (
               SELECT lo+mod(floor(extract(epoch FROM now())/300)*$5::bigint,
                             hi::numeric-lo+1)::bigint AS id
               FROM bounds WHERE lo IS NOT NULL AND hi>=lo
             ), after_pivot AS MATERIALIZED (
               SELECT b.id,b.title,b.owner_user_id FROM eligible_organic b
               WHERE b.id>=(SELECT id FROM pivot)
                 AND NOT EXISTS(SELECT 1 FROM recent r WHERE r.id=b.id)
               ORDER BY b.id
               LIMIT (SELECT slots-(SELECT count(*) FROM recent) FROM budget)
             ), before_pivot AS (
               SELECT b.id,b.title,b.owner_user_id FROM eligible_organic b
               WHERE b.id<(SELECT id FROM pivot)
                 AND NOT EXISTS(SELECT 1 FROM recent r WHERE r.id=b.id)
               ORDER BY b.id
               LIMIT (SELECT slots-(SELECT count(*) FROM recent)
                                  -(SELECT count(*) FROM after_pivot) FROM budget)
             ), organic_pool AS (
               SELECT id AS book_id,title,owner_user_id,NULL::bigint AS campaign_id,
                      NULL::bigint AS revision,NULL::smallint AS priority,
                      NULL::bigint AS daily_view_target,false AS pacing_eligible
               FROM (SELECT * FROM recent UNION ALL SELECT * FROM after_pivot
                     UNION ALL SELECT * FROM before_pivot) organic
             )
             SELECT p.*,floor(extract(epoch FROM now())/300)::bigint AS bucket,
                    floor(extract(epoch FROM now()))::bigint AS now_epoch
             FROM (SELECT * FROM editorial_pool UNION ALL SELECT * FROM organic_pool) p"
        );
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(viewer.map(|v| v.user_id))
            .bind(viewer.map(|v| v.session_digest.as_slice()))
            .bind(EDITORIAL_POOL_LIMIT)
            .bind(i64::try_from(MAX_CANDIDATES).map_err(|_| EditorialError::Unavailable)?)
            .bind(WALK_STRIDE)
            .fetch_all(&mut **tx)
            .await?;
        Ok(rows)
    }
}
