use super::{limits, PgEditorial};
use crate::domain::editorial::*;
use crate::domain::home_allocation::MAX_CANDIDATES;
use crate::domain::home_mix::{allocate, Candidate, Policy, Source};
use async_trait::async_trait;
use sqlx::Row;
use tor_contracts::exposure::{
    CardObservation, EditorialObservationGuard, ObservationGuardError, PromotionSlot,
};

// A4 candidate-first selection: preserve exact live ACL, winner receipts and
// host/genre guard for both allocators. Only the terminal home policy differs.
macro_rules! live_choices_sql {
    () => {
        "WITH live_campaigns AS MATERIALIZED (
          SELECT DISTINCT ON (c.book_id) c.* FROM editorial_campaigns c
          WHERE c.slot=$2 AND c.status='active' AND c.starts_at<=now() AND c.ends_at>now()
          ORDER BY c.book_id,c.priority DESC,c.id
        ), candidate_rows AS MATERIALIZED (
          SELECT c.id,c.revision,c.book_id,c.priority,c.slot,false AS is_host
          FROM live_campaigns c
          WHERE ($3::bigint IS NULL OR c.book_id<>$3)
          UNION ALL
          SELECT NULL::bigint,NULL::bigint,$3::bigint,NULL::smallint,$2::text,true
          WHERE $3::bigint IS NOT NULL
        ), visible AS MATERIALIZED (
          SELECT c.id,c.revision,c.book_id,c.priority,c.slot,c.is_host,b.title
          FROM candidate_rows c
          JOIN LATERAL (
            SELECT v.id,v.title,v.access_level FROM rec_materializable_books v
            WHERE v.id=c.book_id OFFSET 0
          ) b ON true
          WHERE ($1::bigint IS NULL OR EXISTS(SELECT 1 FROM users u JOIN sessions s ON s.user_id=u.id
              WHERE u.id=$1 AND u.account_state='active' AND s.token_hash=$4 AND s.revoked_at IS NULL AND s.expires_at>now()))
            AND (b.access_level='basic'
              OR (b.access_level='adult' AND EXISTS(SELECT 1 FROM users u WHERE u.id=$1 AND u.account_state='active' AND (u.adult_enabled OR EXISTS(SELECT 1 FROM user_level_grants g WHERE g.user_id=u.id AND g.level='pro_adult' AND g.is_active))))
              OR (b.access_level='pro_adult' AND EXISTS(SELECT 1 FROM users u JOIN user_level_grants g ON g.user_id=u.id WHERE u.id=$1 AND u.account_state='active' AND g.level='pro_adult' AND g.is_active)))
            AND NOT EXISTS(SELECT 1 FROM rec_book_preferences p WHERE p.user_id=$1 AND p.book_id=b.id AND p.hidden AND p.expires_at>now())
            AND NOT EXISTS(SELECT 1 FROM rec_topic_preferences p JOIN books source_book ON source_book.id=b.id
              WHERE p.user_id=$1 AND (source_book.genres && p.excluded_genres
                OR source_book.tags && p.excluded_tags OR source_book.fandoms && p.excluded_fandoms
                OR source_book.owner_user_id=ANY(p.excluded_owner_ids)))
        ), choices AS (
          SELECT c.id,c.revision,c.book_id,c.title,c.priority,
            1::bigint AS duplicate_rank
          FROM visible c
          WHERE NOT c.is_host
            AND ($3::bigint IS NULL OR EXISTS(SELECT 1 FROM visible WHERE is_host))
            AND (c.slot NOT IN ('home_featured','home_promo_strip') OR (
              NOT EXISTS(SELECT 1 FROM reader_book_positions p WHERE p.user_id=$1 AND p.book_id=c.book_id)
              AND NOT EXISTS(SELECT 1 FROM reader_chapter_starts p WHERE p.user_id=$1 AND p.book_id=c.book_id)
              AND NOT EXISTS(SELECT 1 FROM reader_chapter_completions p WHERE p.user_id=$1 AND p.book_id=c.book_id)
            ))
            -- Only the free-chapter shelf has an editorial genre guard.
            -- With complete, explicitly disjoint genres and no shared tags,
            -- an administrator's priority cannot displace relevant organic books.
            -- Missing metadata is not proof of incompatibility, so fall back.
            AND (c.slot<>'chapter_end_free' OR NOT EXISTS (
              SELECT 1 FROM books host_book
              JOIN books promoted_book ON promoted_book.id=c.book_id
              WHERE host_book.id=$3
                AND COALESCE(cardinality(host_book.genres),0)>0
                AND COALESCE(cardinality(promoted_book.genres),0)>0
                AND NOT(host_book.genres && promoted_book.genres)
                AND NOT(COALESCE(host_book.tags,ARRAY[]::text[])
                        && COALESCE(promoted_book.tags,ARRAY[]::text[]))
            ))
        "
    };
}

const STRICT_LIVE_SQL: &str = concat!(
    live_choices_sql!(),
    "), eligible AS (
          SELECT id,revision,book_id,title,priority,
            row_number() OVER(PARTITION BY priority ORDER BY id)-1 AS position,
            count(*) OVER(PARTITION BY priority) AS cohort_size
          FROM choices WHERE duplicate_rank=1
        ) SELECT id,revision,book_id,title FROM eligible
          ORDER BY priority DESC,
            CASE WHEN $2='home_promo_strip' THEN
              mod(position+cohort_size-mod(floor(extract(epoch FROM now())/300)::bigint,cohort_size),cohort_size)
            ELSE position END,id
          LIMIT (CASE WHEN $2='home_promo_strip' THEN 40 ELSE 4 END)"
);
const WEIGHTED_HOME_SQL: &str = concat!(
    "SELECT pool.*, source_book.owner_user_id FROM (",
    live_choices_sql!(),
    "), eligible AS (
          SELECT id,revision,book_id,title,priority,
            row_number() OVER(ORDER BY id)-1 AS position,
            count(*) OVER() AS pool_size,
            floor(extract(epoch FROM now())/300)::bigint AS bucket
          FROM choices WHERE duplicate_rank=1
        ) SELECT id,revision,book_id,title,priority,bucket FROM eligible
          ORDER BY CASE WHEN $2='home_promo_strip' THEN 0 ELSE priority END DESC,
            CASE WHEN $2='home_promo_strip' THEN
              mod(position+pool_size-mod(bucket*$5::bigint,pool_size),pool_size)
            ELSE id END,id
          LIMIT (CASE WHEN $2='home_promo_strip' THEN $5::bigint ELSE 4 END)",
    ") pool JOIN books source_book ON source_book.id=pool.book_id"
);

impl PgEditorial {
    /// Narrow report scope; the receiving report still applies current B access.
    /// Draft/paused/ended assignments are meaningful even before the first event.
    pub async fn assigned_book(&self, campaign_id: i64) -> Result<Option<i64>, EditorialError> {
        if campaign_id <= 0 {
            return Err(EditorialError::Invalid);
        }
        let mut tx = self.pool.begin().await?;
        limits(&mut tx, true).await?;
        let book = sqlx::query_scalar("SELECT book_id FROM editorial_campaigns WHERE id=$1")
            .bind(campaign_id)
            .fetch_optional(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(book)
    }
    /// Negative hint for optional SSR. Never authorizes a campaign or viewer.
    /// A concurrent activation can appear on the next request.
    pub async fn has_live_candidates(
        &self,
        slot: PromotionSlot,
        host: Option<i64>,
    ) -> Result<bool, EditorialError> {
        let query = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM editorial_campaigns c
             JOIN rec_materializable_books b ON b.id=c.book_id
             WHERE c.slot=$1 AND c.status='active'
               AND c.starts_at<=now() AND c.ends_at>now()
               AND ($2::bigint IS NULL OR c.book_id<>$2))",
        )
        .bind(slot.as_str())
        .bind(host);
        if matches!(
            slot,
            PromotionSlot::HomePromoStrip | PromotionSlot::HomeFeatured
        ) {
            // Home can consult more than one placement in a request. Bound
            // lock waits on PostgreSQL, not just on the cancelled HTTP future.
            let mut tx = self.pool.begin().await?;
            limits(&mut tx, true).await?;
            let present = query.fetch_one(&mut *tx).await?;
            tx.commit().await?;
            Ok(present)
        } else {
            // Preserve the single-statement negative probe and the caller's
            // existing deadline for book/chapter surfaces. A positive result
            // still requires the bounded authorized live_cards transaction.
            Ok(query.fetch_one(&self.pool).await?)
        }
    }

    pub(super) async fn live_cards(
        &self,
        viewer: Option<&Viewer>,
        slot: PromotionSlot,
        host: Option<i64>,
    ) -> Result<Vec<EditorialCard>, EditorialError> {
        if viewer.is_some_and(|viewer| viewer.user_id <= 0)
            || host.is_some_and(|id| id <= 0)
            || (!slot.supports_root() && host.is_none())
        {
            return Err(EditorialError::Invalid);
        }
        let mut tx = self.pool.begin().await?;
        limits(&mut tx, true).await?;
        let weighted_home = slot == PromotionSlot::HomePromoStrip;
        let query = sqlx::query(if weighted_home {
            WEIGHTED_HOME_SQL
        } else {
            STRICT_LIVE_SQL
        })
        .bind(viewer.map(|v| v.user_id))
        .bind(slot.as_str())
        .bind(host)
        .bind(viewer.map(|v| v.session_digest.as_slice()));
        let rows = if weighted_home {
            query
                .bind(i64::try_from(MAX_CANDIDATES).map_err(|_| EditorialError::Unavailable)?)
                .fetch_all(&mut *tx)
                .await?
        } else {
            query.fetch_all(&mut *tx).await?
        };
        // Rows are owned. Release the DB transaction before CPU-only sampling
        // and card construction; commit failure still fails closed.
        tx.commit().await?;
        let order = if slot == PromotionSlot::HomePromoStrip && !rows.is_empty() {
            let bucket: i64 = rows[0].try_get("bucket")?;
            let candidates = rows
                .iter()
                .map(|row| {
                    let priority: i16 = row.try_get("priority")?;
                    let weight =
                        u32::try_from(priority).map_err(|_| EditorialError::Unavailable)?;
                    Ok(Candidate {
                        book_id: row.try_get("book_id")?,
                        owner_user_id: row.try_get("owner_user_id")?,
                        source: Source::Editorial,
                        weight: weight + 1,
                    })
                })
                .collect::<Result<Vec<_>, EditorialError>>()?;
            allocate(&candidates, Policy::editorial_only(), bucket)
                .map_err(|_| EditorialError::Unavailable)?
                .indices
        } else {
            (0..rows.len()).collect()
        };
        let cards = order
            .into_iter()
            .map(|index| {
                let row = &rows[index];
                Ok(EditorialCard {
                    campaign_id: row.try_get("id")?,
                    revision: row.try_get("revision")?,
                    book_id: row.try_get("book_id")?,
                    title: row.try_get("title")?,
                    slot,
                })
            })
            .collect::<Result<Vec<_>, EditorialError>>()?;
        Ok(cards)
    }

    /// The collector separately checks current viewer/Book access. This port
    /// only confirms that a genuine, still-current editorial assignment exists.
    pub async fn valid_observation(&self, card: &CardObservation) -> Result<bool, EditorialError> {
        let Some(placement) = card.editorial else {
            return Ok(false);
        };
        if !card.valid() {
            return Ok(false);
        }
        let mut tx = self.pool.begin().await?;
        limits(&mut tx, true).await?;
        let valid=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM editorial_campaigns c JOIN rec_materializable_books b ON b.id=c.book_id
          WHERE c.id=$1 AND c.revision=$2 AND c.book_id=$3 AND c.slot=$4
            AND c.status='active' AND c.starts_at<=clock_timestamp() AND c.ends_at>clock_timestamp())")
            .bind(placement.campaign_id).bind(placement.revision).bind(card.book_id).bind(placement.slot.as_str())
            .fetch_one(&mut *tx).await?;
        tx.commit().await?;
        Ok(valid)
    }
}
#[async_trait]
impl EditorialObservationGuard for PgEditorial {
    async fn allowed(&self, card: &CardObservation) -> Result<bool, ObservationGuardError> {
        self.valid_observation(card)
            .await
            .map_err(|_| ObservationGuardError::Unavailable)
    }
    async fn campaign_book(&self, campaign_id: i64) -> Result<Option<i64>, ObservationGuardError> {
        self.assigned_book(campaign_id)
            .await
            .map_err(|_| ObservationGuardError::Unavailable)
    }
}
