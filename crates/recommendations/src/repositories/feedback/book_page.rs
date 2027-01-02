//! Book detail relation shelves: bounded candidates, live ACL and preferences.
//! A team membership or a recommendation never grants access to a chapter.
use super::discovery::{KEYED_ACTOR_DISCOVERY_CTE, REC_CANDIDATES_CTE};
use super::{FeedbackError, PgRecommendations};
use rand::seq::SliceRandom;
use sqlx::Row;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BookShelfCard {
    pub id: i64,
    pub title: String,
}

#[derive(Default)]
pub struct BookPageShelves {
    pub creator_random: Vec<BookShelfCard>,
    pub creator_top: Vec<BookShelfCard>,
    pub team: Vec<BookShelfCard>,
}

impl PgRecommendations {
    /// Select from at most 512 eligible creator titles (recent first),
    /// then rank that bounded pool by actual likes. No site-wide rank scan.
    /// Team cards require a current membership of both book owners.
    pub async fn book_page_shelves(
        &self,
        actor: Option<i64>,
        book: i64,
    ) -> Result<BookPageShelves, FeedbackError> {
        if book <= 0 || actor.is_some_and(|id| id <= 0) {
            return Err(FeedbackError::Invalid);
        }
        let topics = self.topic_scope_cte().await?;
        let sql = format!(
            "{KEYED_ACTOR_DISCOVERY_CTE}, {topics}, {REC_CANDIDATES_CTE},
             origin AS MATERIALIZED (
                SELECT b.id,b.owner_user_id,COALESCE(p.enabled,TRUE) AS enabled,
                       COALESCE(p.mode,'popular') AS mode
                FROM books b JOIN rec_actor_books v ON v.id=b.id
                JOIN users u ON u.id=b.owner_user_id AND u.account_state='active'
                LEFT JOIN book_creator_promo p ON p.book_id=b.id AND p.owner_id=b.owner_user_id
                WHERE b.id=$2 AND b.lifecycle_status NOT IN ('ordinary_deleted','pending_deletion')
                  AND EXISTS(SELECT 1 FROM book_members m
                    WHERE m.book_id=b.id AND m.user_id=b.owner_user_id
                      AND m.role='owner' AND m.is_active)
             ), owner_pool AS MATERIALIZED (
                SELECT v.id,v.title,o.mode
                FROM origin o JOIN books b ON b.owner_user_id=o.owner_user_id
                JOIN rec_actor_candidates v ON v.id=b.id
                WHERE o.enabled AND b.id<>o.id
                  AND b.lifecycle_status NOT IN ('ordinary_deleted','pending_deletion')
                  AND (o.mode<>'pool' OR EXISTS(
                      SELECT 1 FROM book_creator_promo_pool pp
                      WHERE pp.book_id=o.id AND pp.target_id=b.id))
                  AND NOT EXISTS(SELECT 1 FROM book_related_directed_links link
                      WHERE link.source_book_id=o.id AND link.target_book_id=b.id)
                  AND NOT EXISTS(SELECT 1 FROM rec_book_preferences f
                    WHERE f.user_id=$1 AND f.book_id=b.id AND f.hidden AND f.expires_at>now())
                  AND EXISTS(SELECT 1 FROM book_members m
                    WHERE m.book_id=b.id AND m.user_id=b.owner_user_id
                      AND m.role='owner' AND m.is_active)
                ORDER BY CASE WHEN o.mode IN ('pool','random') THEN random() END,
                         b.id DESC LIMIT 512
             ), source_teams AS MATERIALIZED (
                SELECT tb.team_id
                FROM origin o JOIN translation_team_books tb ON tb.book_id=o.id AND tb.is_active AND NOT tb.team_hidden
                JOIN translation_teams t ON t.id=tb.team_id
                JOIN users tu ON tu.id=t.owner_user_id AND tu.account_state='active'
                WHERE o.owner_user_id=t.owner_user_id OR EXISTS(
                    SELECT 1 FROM translation_team_members m
                    WHERE m.team_id=t.id AND m.user_id=o.owner_user_id)
                ORDER BY tb.team_id LIMIT 16
             ), team_pool AS (
                SELECT DISTINCT candidate.id,candidate.title
                FROM source_teams st
                CROSS JOIN LATERAL (
                    SELECT v.id,v.title
                    FROM translation_team_books tb
                    JOIN translation_teams t ON t.id=tb.team_id
                    JOIN books b ON b.id=tb.book_id
                    JOIN rec_actor_candidates v ON v.id=b.id
                    JOIN users u ON u.id=b.owner_user_id AND u.account_state='active'
                    WHERE tb.team_id=st.team_id AND tb.is_active AND NOT tb.team_hidden AND b.id<>$2
                      AND b.lifecycle_status NOT IN ('ordinary_deleted','pending_deletion')
                      AND NOT EXISTS(SELECT 1 FROM book_related_directed_links link
                          WHERE link.source_book_id=$2 AND link.target_book_id=b.id)
                      AND (b.owner_user_id=t.owner_user_id OR EXISTS(
                          SELECT 1 FROM translation_team_members m
                          WHERE m.team_id=t.id AND m.user_id=b.owner_user_id))
                      AND NOT EXISTS(SELECT 1 FROM rec_book_preferences f
                          WHERE f.user_id=$1 AND f.book_id=b.id AND f.hidden AND f.expires_at>now())
                      AND EXISTS(SELECT 1 FROM book_members m
                          WHERE m.book_id=b.id AND m.user_id=b.owner_user_id
                            AND m.role='owner' AND m.is_active)
                    ORDER BY tb.created_at DESC,tb.book_id DESC LIMIT 12
                ) candidate
                ORDER BY candidate.id DESC LIMIT 6
             ), ranked_owner AS (
                SELECT p.id,p.title,CASE WHEN p.mode='popular' THEN
                    (SELECT count(*) FROM book_likes l WHERE l.book_id=p.id)
                    ELSE 0::bigint END AS likes,p.mode
                FROM owner_pool p
                WHERE NOT EXISTS(SELECT 1 FROM team_pool t WHERE t.id=p.id)
             )
             SELECT id,title,likes,0::integer AS shelf,mode FROM ranked_owner
             UNION ALL
             SELECT id,title,0::bigint AS likes,1::integer AS shelf,NULL::text AS mode FROM team_pool
             ORDER BY shelf,likes DESC,id DESC"
        );
        let rows = tokio::time::timeout(
            std::time::Duration::from_millis(100),
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(actor)
                .bind(book)
                .fetch_all(&self.pool),
        )
        .await
        .map_err(|_| FeedbackError::Unavailable)??;
        let mut owner = Vec::new();
        let mut team = Vec::new();
        let mut random = false;
        for row in rows {
            let card = BookShelfCard {
                id: row.try_get("id")?,
                title: row.try_get("title")?,
            };
            if row.try_get::<i32, _>("shelf")? == 0 {
                let mode: String = row.try_get("mode")?;
                random = matches!(mode.as_str(), "random" | "pool");
                owner.push(card);
            } else {
                team.push(card);
            }
        }
        Ok(select(owner, team, random))
    }
}

fn select(
    mut owner: Vec<BookShelfCard>,
    mut team: Vec<BookShelfCard>,
    random: bool,
) -> BookPageShelves {
    team.truncate(6);
    owner.retain(|candidate| !team.iter().any(|card| card.id == candidate.id));
    if random {
        owner.shuffle(&mut rand::thread_rng());
    }
    owner.truncate(6);
    BookPageShelves {
        creator_random: Vec::new(),
        creator_top: owner,
        team,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shelves_are_bounded_and_keep_rank_order() {
        let cards: Vec<_> = (1..=80)
            .map(|id| BookShelfCard {
                id,
                title: format!("Book {id}"),
            })
            .collect();
        let shelves = select(cards.clone(), cards.clone(), false);
        assert_eq!(shelves.team.len(), 6);
        assert_eq!(shelves.creator_top, cards[6..12]);
        assert!(shelves.creator_random.is_empty());
        for _ in 0..10 {
            let random = select(cards[..60].to_vec(), cards.clone(), true);
            let mut ids: Vec<_> = random.creator_top.iter().map(|card| card.id).collect();
            assert!(ids.iter().all(|id| (7..=60).contains(id)));
            ids.sort_unstable();
            ids.dedup();
            assert_eq!(ids.len(), 6);
        }
        let empty = select(Vec::new(), cards, true);
        assert!(empty.creator_top.is_empty());
        assert_eq!(empty.team.len(), 6);
    }
}
