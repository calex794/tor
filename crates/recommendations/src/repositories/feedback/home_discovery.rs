//! HOME-05D3C: personalize a bounded aggregate-only discovery scope.
//! No anonymous or unqualified book may enter this explicitly relevant shelf.
use super::{FeedbackError, PgRecommendations};
use crate::repositories::exposure::{HomeDiscoverySnapshot, MAX_HOME_DISCOVERY_BOOKS};
use sqlx::Row;
use std::{cmp::Reverse, collections::BTreeSet, time::Duration};

mod comparison;
pub use comparison::{Comparison, ReturnSample};

const MAX_CARDS: usize = 12;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HomeDiscoveryCard {
    pub book_id: i64,
    pub title: String,
    pub language: String,
    pub author_name: String,
    pub genres: Vec<String>,
}

const LIVE_RELEVANT_SQL: &str = "
    SELECT b.id,b.title,b.target_language,b.author_name,b.genres,b.tags,b.fandoms
    FROM unnest($3::bigint[]) WITH ORDINALITY AS scope(id,ord)
    JOIN rec_materializable_books visible ON visible.id=scope.id
    JOIN books b ON b.id=visible.id
    WHERE visible.access_level='basic' AND b.lifecycle_status<>'ordinary_deleted'
      AND EXISTS(SELECT 1 FROM sessions s JOIN users u ON u.id=s.user_id
         WHERE s.user_id=$1 AND s.token_hash=$2 AND u.account_state='active'
           AND s.revoked_at IS NULL AND s.expires_at>now())
      AND $7::bigint BETWEEN floor(extract(epoch FROM now()))::bigint-120
                         AND floor(extract(epoch FROM now()))::bigint
      AND $8::bigint=floor((extract(epoch FROM now())-900)/3600)::bigint*3600
      AND NOT EXISTS(SELECT 1 FROM rec_book_preferences p
         WHERE p.user_id=$1 AND p.book_id=b.id AND p.hidden AND p.expires_at>now())
      AND NOT EXISTS(SELECT 1 FROM rec_topic_preferences p WHERE p.user_id=$1
         AND (b.genres && p.excluded_genres OR b.tags && p.excluded_tags
              OR b.fandoms && p.excluded_fandoms OR b.owner_user_id=ANY(p.excluded_owner_ids)))
      AND (b.genres && $4::text[] OR b.tags && $5::text[] OR b.fandoms && $6::text[])
      AND EXISTS(SELECT 1 FROM chapters c
         JOIN chapter_publications p ON p.chapter_id=c.id
         JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
         WHERE c.book_id=b.id AND c.visibility='public' AND c.access_level='free'
           AND NOT c.admin_hold AND NOT c.is_deleted
           AND (c.reader_released_at IS NULL OR c.reader_released_at<=now()))
    ORDER BY scope.ord";

impl PgRecommendations {
    /// Trusted internal snapshot from FLOW; no profile is stored in the shared
    /// cache. Re-read explicit/ranked/bookmark interests and live exclusions.
    /// The caller must omit this optional shelf on unavailability.
    pub async fn home_underexposed_cards(
        &self,
        actor: i64,
        digest: &[u8; 32],
        snapshot: &HomeDiscoverySnapshot,
    ) -> Result<Vec<HomeDiscoveryCard>, FeedbackError> {
        let ranked = self
            .ranked_discovery(actor, digest, snapshot, false)
            .await?;
        Ok(ranked.into_iter().map(|(_, card)| card).collect())
    }

    async fn ranked_discovery(
        &self,
        actor: i64,
        digest: &[u8; 32],
        snapshot: &HomeDiscoverySnapshot,
        preview: bool,
    ) -> Result<Vec<(u8, HomeDiscoveryCard)>, FeedbackError> {
        if actor <= 0
            || snapshot.rows.len() > MAX_HOME_DISCOVERY_BOOKS
            || snapshot.rows.iter().any(|row| row.book_id <= 0)
            || snapshot
                .rows
                .iter()
                .map(|row| row.book_id)
                .collect::<BTreeSet<_>>()
                .len()
                != snapshot.rows.len()
        {
            return Err(FeedbackError::Invalid);
        }
        if !snapshot.healthy {
            return Ok(Vec::new());
        }
        let ids = snapshot
            .rows
            .iter()
            .filter(|row| row.is_underexposed())
            .map(|row| row.book_id)
            .collect::<Vec<_>>();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        tokio::time::timeout(
            Duration::from_millis(150),
            self.home_underexposed_inner(actor, digest, snapshot, &ids, preview),
        )
        .await
        .map_err(|_| FeedbackError::Unavailable)?
    }

    async fn home_underexposed_inner(
        &self,
        actor: i64,
        digest: &[u8; 32],
        snapshot: &HomeDiscoverySnapshot,
        ids: &[i64],
        preview: bool,
    ) -> Result<Vec<(u8, HomeDiscoveryCard)>, FeedbackError> {
        let mut tx = if preview {
            Some(
                self.pool
                    .begin_with(
                        "BEGIN READ ONLY; SET LOCAL statement_timeout='100ms';
                         SET LOCAL lock_timeout='25ms'; SET LOCAL work_mem='2MB'",
                    )
                    .await?,
            )
        } else {
            None
        };
        let interests = self
            .discovery_interests(actor, digest, tx.as_deref_mut())
            .await?;
        if interests.genres().is_empty()
            && interests.tags().is_empty()
            && interests.fandoms().is_empty()
        {
            return Ok(Vec::new());
        }
        let query = sqlx::query(LIVE_RELEVANT_SQL)
            .bind(actor)
            .bind(digest.as_slice())
            .bind(ids)
            .bind(interests.genres())
            .bind(interests.tags())
            .bind(interests.fandoms())
            .bind(snapshot.checked_at_epoch)
            .bind(snapshot.until_epoch);
        let rows = if let Some(mut tx) = tx {
            let rows = query.fetch_all(&mut *tx).await?;
            tx.commit().await?;
            rows
        } else {
            query.fetch_all(&self.pool).await?
        };
        let mut ranked = Vec::with_capacity(rows.len());
        for row in rows {
            let genres: Vec<String> = row.try_get("genres")?;
            let tags: Vec<String> = row.try_get("tags")?;
            let fandoms: Vec<String> = row.try_get("fandoms")?;
            let score = interests.score(&genres, &tags, &fandoms);
            if score > 0 {
                ranked.push((
                    score,
                    HomeDiscoveryCard {
                        book_id: row.try_get("id")?,
                        title: row.try_get("title")?,
                        language: row.try_get("target_language")?,
                        author_name: row.try_get("author_name")?,
                        genres,
                    },
                ));
            }
        }
        // Stable sort preserves the shared rotation order for equal scores.
        ranked.sort_by_key(|(score, _)| Reverse(*score));
        ranked.truncate(MAX_CARDS);
        Ok(ranked)
    }
}
