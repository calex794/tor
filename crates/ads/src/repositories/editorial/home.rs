//! One snapshot, two disjoint pools, one allocator. No financial candidates.
use super::{begin_read, visibility::VISIBLE_CTE, PgEditorial};
use crate::domain::editorial::{EditorialCard, EditorialError, HomeCard, Viewer};
use crate::domain::home_allocation::MAX_CANDIDATES;
use crate::domain::home_mix::{allocate_home_configured, Candidate, Source};
use crate::domain::home_pacing::{CampaignTarget, PacingSnapshot};
use crate::domain::home_policy::HomePolicy;
use crate::services::home::{validate_exclusions, HomeShelfStore};
use async_trait::async_trait;
use sqlx::{postgres::PgRow, Postgres, Row, Transaction};
use tor_contracts::exposure::PromotionSlot;
use tor_contracts::recommendation::ReaderInterests;

pub(super) const EDITORIAL_POOL_LIMIT: i64 = 256;
// The minimum exploration budget is 256 - 64 = 192 candidates.
pub(super) const WALK_STRIDE: i64 = 192;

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
        self.home_cards_with_interests(viewer, pacing, None).await
    }

    async fn home_cards_with_interests(
        &self,
        viewer: Option<&Viewer>,
        pacing: Option<&PacingSnapshot>,
        interests: Option<&ReaderInterests>,
    ) -> Result<Vec<HomeCard>, EditorialError> {
        self.home_cards_excluding(viewer, pacing, interests, &[])
            .await
    }

    async fn home_cards_excluding(
        &self,
        viewer: Option<&Viewer>,
        pacing: Option<&PacingSnapshot>,
        interests: Option<&ReaderInterests>,
        excluded: &[i64],
    ) -> Result<Vec<HomeCard>, EditorialError> {
        self.home_cards_configured(viewer, pacing, interests, excluded, HomePolicy::default())
            .await
    }

    async fn home_cards_configured(
        &self,
        viewer: Option<&Viewer>,
        pacing: Option<&PacingSnapshot>,
        interests: Option<&ReaderInterests>,
        excluded: &[i64],
        policy: HomePolicy,
    ) -> Result<Vec<HomeCard>, EditorialError> {
        validate_exclusions(excluded)?;
        if viewer.is_some_and(|viewer| viewer.user_id <= 0) {
            return Err(EditorialError::Invalid);
        }
        let empty = ReaderInterests::default();
        let interests = if viewer.is_some() && policy.personalization_percent() > 0 {
            interests.unwrap_or(&empty)
        } else {
            &empty
        };
        let rows = if let Some(cache) = &self.home_rank {
            match cache.rows(&self.pool, viewer, interests, excluded).await {
                Ok(rows) => rows,
                Err(_) => {
                    let attempt = super::home_rank::route::Attempt::new("reference");
                    let rows = self.sql_home_rows(viewer, interests, excluded).await;
                    attempt.finish(if rows.is_ok() { "ok" } else { "error" });
                    rows?
                }
            }
        } else {
            self.sql_home_rows(viewer, interests, excluded).await?
        };
        cards_from_rows(rows, pacing, interests, policy)
    }
}

impl PgEditorial {
    async fn sql_home_rows(
        &self,
        viewer: Option<&Viewer>,
        interests: &ReaderInterests,
        excluded: &[i64],
    ) -> Result<Vec<PgRow>, EditorialError> {
        let mut tx = begin_read(&self.pool).await?;
        // The HTTP optional shelf has a 250 ms budget. Stop database work
        // before that deadline rather than continuing after caller cancellation.
        sqlx::query("SET LOCAL statement_timeout='180ms'")
            .execute(&mut *tx)
            .await?;
        let rows = if viewer.is_none() {
            match Self::guest_home_rows_in(&mut tx, excluded).await? {
                Some(rows) => rows,
                None => Self::sql_home_rows_in(&mut tx, viewer, interests, excluded).await?,
            }
        } else {
            Self::sql_home_rows_in(&mut tx, viewer, interests, excluded).await?
        };
        tx.commit().await?;
        Ok(rows)
    }

    pub(super) async fn sql_home_rows_in(
        tx: &mut Transaction<'_, Postgres>,
        viewer: Option<&Viewer>,
        interests: &ReaderInterests,
        excluded: &[i64],
    ) -> Result<Vec<PgRow>, EditorialError> {
        let [strong_genres, strong_tags, strong_fandoms] = interests.strong_topics();
        // Active assignments are classified exclusively as editorial before
        // applying either pool limit. Do not silently relabel overflow as organic.
        // Return at most MAX_CANDIDATES total. The unused editorial budget
        // goes to organic candidates; reserve at most one quarter for recent
        // books and sweep the full positive ID range with a rotating cursor.
        // Reserve half the preferred organic budget for strongest terms using
        // predicates eligible for the existing partial taxonomy GIN indexes.
        // Discover matching IDs before the expensive live visibility joins.
        // Materialize only metadata IDs, never authorization or a truncated
        // candidate pool; each selected ID still traverses eligible_organic.
        let sql = format!(
            "{VISIBLE_CTE},
             available AS NOT MATERIALIZED (
               SELECT * FROM visible WHERE NOT (id=ANY($12::bigint[]))
             ), live_campaigns AS MATERIALIZED (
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
                      c.daily_view_target,c.pacing_eligible,
                      (b.genres && $6::text[] OR b.tags && $7::text[] OR b.fandoms && $8::text[]) IS TRUE AS relevant
               FROM live_campaigns c
               JOIN LATERAL (
                 SELECT b.title,b.owner_user_id,b.genres,b.tags,b.fandoms FROM available b
                 WHERE b.id=c.book_id OFFSET 0
               ) b ON true
             ), ranked AS (
               SELECT active.*,row_number() OVER(ORDER BY campaign_id)-1 AS position,
                      count(*) OVER() AS pool_size
               FROM active
             ), preferred_editorial AS MATERIALIZED (
               SELECT book_id,title,owner_user_id,campaign_id,revision,priority,
                      daily_view_target,pacing_eligible,relevant
               FROM ranked WHERE relevant
               ORDER BY mod(position+pool_size-mod(
                 floor(extract(epoch FROM now())/300)::bigint*$3::bigint,pool_size),pool_size),
                 campaign_id
               LIMIT $3/2
             ), rotating_editorial AS (
               SELECT book_id,title,owner_user_id,campaign_id,revision,priority,
                      daily_view_target,pacing_eligible,relevant
               FROM ranked r
               WHERE NOT EXISTS(SELECT 1 FROM preferred_editorial p WHERE p.book_id=r.book_id)
               ORDER BY mod(position+pool_size-mod(
                 floor(extract(epoch FROM now())/300)::bigint*$3::bigint,pool_size),pool_size),
                 campaign_id
               LIMIT ($3-(SELECT count(*) FROM preferred_editorial))
             ), editorial_pool AS MATERIALIZED (
               SELECT * FROM preferred_editorial UNION ALL SELECT * FROM rotating_editorial
             ), budget AS (
               SELECT $4::bigint-count(*) AS slots FROM editorial_pool
             ), eligible_organic AS NOT MATERIALIZED (
               SELECT b.id,b.title,b.owner_user_id,b.created_at,
                      (b.genres && $6::text[] OR b.tags && $7::text[] OR b.fandoms && $8::text[]) IS TRUE AS relevant
               FROM available b
               WHERE b.id>0 AND NOT EXISTS(SELECT 1 FROM active a WHERE a.book_id=b.id)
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
             ), strong_metadata AS MATERIALIZED (
               SELECT id FROM books
               WHERE id>0 AND visibility='public' AND NOT admin_hold AND NOT is_deleted
                 AND (cardinality($9::text[])>0 OR cardinality($10::text[])>0 OR cardinality($11::text[])>0)
                 AND (genres && $9::text[] OR tags && $10::text[] OR fandoms && $11::text[])
               ORDER BY id
             ), strong_after AS MATERIALIZED (
               SELECT b.id,b.title,b.owner_user_id,b.relevant
               FROM strong_metadata m CROSS JOIN LATERAL (
                 SELECT * FROM eligible_organic b WHERE b.id=m.id OFFSET 0
               ) b
               WHERE m.id>=(SELECT id FROM pivot)
               ORDER BY m.id LIMIT (SELECT slots/4 FROM budget)
             ), strong_before AS (
               SELECT b.id,b.title,b.owner_user_id,b.relevant
               FROM strong_metadata m CROSS JOIN LATERAL (
                 SELECT * FROM eligible_organic b WHERE b.id=m.id OFFSET 0
               ) b
               WHERE m.id<(SELECT id FROM pivot)
               ORDER BY m.id
               LIMIT (SELECT slots/4-(SELECT count(*) FROM strong_after) FROM budget)
             ), strong_pool AS MATERIALIZED (
               SELECT * FROM strong_after UNION ALL SELECT * FROM strong_before
             ), matched_metadata AS MATERIALIZED (
               SELECT id FROM books
               WHERE id>0 AND visibility='public' AND NOT admin_hold AND NOT is_deleted
                 AND (cardinality($6::text[])>0 OR cardinality($7::text[])>0 OR cardinality($8::text[])>0)
                 AND (genres && $6::text[] OR tags && $7::text[] OR fandoms && $8::text[])
               ORDER BY id
             ), matched_after AS MATERIALIZED (
               SELECT b.id,b.title,b.owner_user_id,b.relevant
               FROM matched_metadata m CROSS JOIN LATERAL (
                 SELECT * FROM eligible_organic b WHERE b.id=m.id AND b.relevant OFFSET 0
               ) b
               WHERE m.id>=(SELECT id FROM pivot)
                 AND NOT EXISTS(SELECT 1 FROM strong_pool s WHERE s.id=m.id)
               ORDER BY m.id
               LIMIT (SELECT slots/2-(SELECT count(*) FROM strong_pool) FROM budget)
             ), matched_before AS (
               SELECT b.id,b.title,b.owner_user_id,b.relevant
               FROM matched_metadata m CROSS JOIN LATERAL (
                 SELECT * FROM eligible_organic b WHERE b.id=m.id AND b.relevant OFFSET 0
               ) b
               WHERE m.id<(SELECT id FROM pivot)
                 AND NOT EXISTS(SELECT 1 FROM strong_pool s WHERE s.id=m.id)
               ORDER BY m.id
               LIMIT (SELECT slots/2-(SELECT count(*) FROM strong_pool)
                       -(SELECT count(*) FROM matched_after) FROM budget)
             ), preferred AS MATERIALIZED (
               SELECT * FROM strong_pool UNION ALL
               SELECT * FROM matched_after UNION ALL SELECT * FROM matched_before
             ), recent AS MATERIALIZED (
               SELECT id,title,owner_user_id,relevant FROM eligible_organic b
               WHERE NOT EXISTS(SELECT 1 FROM preferred p WHERE p.id=b.id)
               ORDER BY created_at DESC,id DESC
               LIMIT (SELECT slots/4 FROM budget)
             ), after_pivot AS MATERIALIZED (
               SELECT b.id,b.title,b.owner_user_id,b.relevant FROM eligible_organic b
               WHERE b.id>=(SELECT id FROM pivot)
                 AND NOT EXISTS(SELECT 1 FROM recent r WHERE r.id=b.id)
                 AND NOT EXISTS(SELECT 1 FROM preferred p WHERE p.id=b.id)
               ORDER BY b.id
               LIMIT (SELECT slots-(SELECT count(*) FROM recent)
                                  -(SELECT count(*) FROM preferred) FROM budget)
             ), before_pivot AS (
               SELECT b.id,b.title,b.owner_user_id,b.relevant FROM eligible_organic b
               WHERE b.id<(SELECT id FROM pivot)
                 AND NOT EXISTS(SELECT 1 FROM recent r WHERE r.id=b.id)
                 AND NOT EXISTS(SELECT 1 FROM preferred p WHERE p.id=b.id)
               ORDER BY b.id
               LIMIT (SELECT slots-(SELECT count(*) FROM recent)
                                  -(SELECT count(*) FROM preferred)
                                  -(SELECT count(*) FROM after_pivot) FROM budget)
             ), organic_pool AS (
               SELECT id AS book_id,title,owner_user_id,NULL::bigint AS campaign_id,
                      NULL::bigint AS revision,NULL::smallint AS priority,
                      NULL::bigint AS daily_view_target,false AS pacing_eligible,relevant
               FROM (SELECT * FROM preferred UNION ALL SELECT * FROM recent
                     UNION ALL SELECT * FROM after_pivot UNION ALL SELECT * FROM before_pivot) organic
             )
             SELECT p.*,floor(extract(epoch FROM now())/300)::bigint AS bucket,
                    floor(extract(epoch FROM now()))::bigint AS now_epoch,
                    COALESCE(meta.genres,ARRAY[]::text[]) AS score_genres,
                    COALESCE(meta.tags,ARRAY[]::text[]) AS score_tags,
                    COALESCE(meta.fandoms,ARRAY[]::text[]) AS score_fandoms
             FROM (SELECT * FROM editorial_pool UNION ALL SELECT * FROM organic_pool) p
             JOIN books meta ON meta.id=p.book_id"
        );
        Ok(sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(viewer.map(|v| v.user_id))
            .bind(viewer.map(|v| v.session_digest.as_slice()))
            .bind(EDITORIAL_POOL_LIMIT)
            .bind(i64::try_from(MAX_CANDIDATES).map_err(|_| EditorialError::Unavailable)?)
            .bind(WALK_STRIDE)
            .bind(interests.genres())
            .bind(interests.tags())
            .bind(interests.fandoms())
            .bind(&strong_genres)
            .bind(&strong_tags)
            .bind(&strong_fandoms)
            .bind(excluded)
            .fetch_all(&mut **tx)
            .await?)
    }
}

// One allocation implementation for SQL and indexed candidate acquisition.
// Keep all HOME-05F4 policy, pacing and weighted relevance rules identical.
pub(super) fn cards_from_rows(
    rows: Vec<PgRow>,
    pacing: Option<&PacingSnapshot>,
    interests: &ReaderInterests,
    policy: HomePolicy,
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
    let mut scores = Vec::with_capacity(rows.len());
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
            (None, None, None) => (
                Source::Organic,
                pacing.map_or(1, |s| s.organic_weight(book_id, now_epoch)),
                HomeCard::Organic { book_id, title },
            ),
            _ => return Err(EditorialError::Unavailable),
        };
        // Score only the already bounded candidate pool. No per-book
        // profile expansion or full-catalogue weighted sort.
        let genres: Vec<String> = row.try_get("score_genres")?;
        let tags: Vec<String> = row.try_get("score_tags")?;
        let fandoms: Vec<String> = row.try_get("score_fandoms")?;
        scores.push(interests.score(&genres, &tags, &fandoms));
        candidates.push(Candidate {
            book_id,
            owner_user_id,
            source,
            weight,
        });
        cards.push(card);
    }
    let allocation = allocate_home_configured(&candidates, &scores, bucket, policy)
        .map_err(|_| EditorialError::Unavailable)?;
    let selected = allocation
        .indices
        .into_iter()
        .map(|index| cards[index].clone())
        .collect();
    Ok(selected)
}
