//! One snapshot, two disjoint pools, one allocator. No financial candidates.
use super::{limits, visibility::VISIBLE_CTE, PgEditorial};
use crate::domain::editorial::{EditorialCard, EditorialError, HomeCard, Viewer};
use crate::domain::home_allocation::MAX_CANDIDATES;
use crate::domain::home_mix::{allocate, Candidate, Policy, Source};
use crate::services::home::HomeShelfStore;
use async_trait::async_trait;
use sqlx::Row;
use tor_contracts::exposure::PromotionSlot;

const POOL_PER_SOURCE: i64 = 256;

#[async_trait]
impl HomeShelfStore for PgEditorial {
    async fn home_cards(&self, viewer: Option<&Viewer>) -> Result<Vec<HomeCard>, EditorialError> {
        if viewer.is_some_and(|viewer| viewer.user_id <= 0) {
            return Err(EditorialError::Invalid);
        }
        let mut tx = self.pool.begin().await?;
        limits(&mut tx, true).await?;
        // Active assignments are classified exclusively as editorial before
        // applying either pool limit. Do not silently relabel overflow as organic.
        // The organic input is deliberately a recent-catalogue pool for now;
        // long-tail exploration and aggregate pacing are later policies.
        let sql = format!(
            "{VISIBLE_CTE},
             active AS MATERIALIZED (
               SELECT DISTINCT ON(c.book_id) c.book_id,b.title,b.owner_user_id,
                      c.id AS campaign_id,c.revision,c.priority
               FROM editorial_campaigns c JOIN visible b ON b.id=c.book_id
               WHERE c.slot='home_promo_strip' AND c.status='active'
                 AND c.starts_at<=now() AND c.ends_at>now()
               ORDER BY c.book_id,c.priority DESC,c.id
             ), ranked AS (
               SELECT active.*,row_number() OVER(ORDER BY campaign_id)-1 AS position,
                      count(*) OVER() AS pool_size
               FROM active
             ), editorial_pool AS (
               SELECT book_id,title,owner_user_id,campaign_id,revision,priority
               FROM ranked
               ORDER BY mod(position+pool_size-mod(
                 floor(extract(epoch FROM now())/300)::bigint*$3::bigint,pool_size),pool_size),
                 campaign_id
               LIMIT $3
             ), organic_pool AS (
               SELECT b.id AS book_id,b.title,b.owner_user_id,NULL::bigint AS campaign_id,
                      NULL::bigint AS revision,NULL::smallint AS priority
               FROM visible b
               WHERE NOT EXISTS(SELECT 1 FROM active a WHERE a.book_id=b.id)
               ORDER BY b.created_at DESC,b.id DESC LIMIT $3
             )
             SELECT p.*,floor(extract(epoch FROM now())/300)::bigint AS bucket
             FROM (SELECT * FROM editorial_pool UNION ALL SELECT * FROM organic_pool) p"
        );
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(viewer.map(|v| v.user_id))
            .bind(viewer.map(|v| v.session_digest.as_slice()))
            .bind(POOL_PER_SOURCE)
            .fetch_all(&mut *tx)
            .await?;
        if rows.len() > MAX_CANDIDATES {
            return Err(EditorialError::Unavailable);
        }
        let Some(first) = rows.first() else {
            tx.commit().await?;
            return Ok(Vec::new());
        };
        let bucket: i64 = first.try_get("bucket")?;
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
                    (
                        Source::Editorial,
                        u32::try_from(priority).map_err(|_| EditorialError::Unavailable)? + 1,
                        HomeCard::Editorial(EditorialCard {
                            campaign_id,
                            revision,
                            book_id,
                            title,
                            slot: PromotionSlot::HomePromoStrip,
                        }),
                    )
                }
                (None, None, None) => (
                    Source::Organic,
                    1,
                    HomeCard::Organic { book_id, title },
                ),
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
        tx.commit().await?;
        Ok(selected)
    }
}
