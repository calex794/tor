//! H-04: bounded summary of existing C/F counters for the current owner's list.
use super::{PgBookStats, RatingStat};
use sqlx::FromRow;
use std::collections::{HashMap, HashSet};

macro_rules! opens_today_sql {
    () => {
        "COALESCE((SELECT sum(d.opens) FROM book_chapter_open_daily d
                 WHERE d.book_id=b.id AND d.day=(now() AT TIME ZONE 'UTC')::date),0)::bigint AS opens_today"
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnerCardReading {
    pub opens_today: i64,
    pub thanks: i64,
    pub work: RatingStat,
    pub translation: RatingStat,
}

#[derive(FromRow)]
struct SummaryRow {
    id: i64,
    opens_today: i64,
    thanks: i64,
    work_sum: i64,
    work_votes: i64,
    translation_sum: i64,
    translation_votes: i64,
}

impl PgBookStats {
    /// One bounded full-candidate projection, only when creating a ranking.
    pub async fn owner_order_opens(
        &self,
        actor: i64,
        ids: &[i64],
    ) -> Result<HashMap<i64, i64>, sqlx::Error> {
        self.order_opens(actor, ids, false).await
    }

    pub async fn workspace_order_opens(
        &self,
        actor: i64,
        ids: &[i64],
    ) -> Result<HashMap<i64, i64>, sqlx::Error> {
        self.order_opens(actor, ids, true).await
    }

    async fn order_opens(
        &self,
        actor: i64,
        ids: &[i64],
        workspace: bool,
    ) -> Result<HashMap<i64, i64>, sqlx::Error> {
        if actor <= 0
            || ids.len() > 16_384
            || ids.iter().any(|id| *id <= 0)
            || ids.iter().copied().collect::<HashSet<_>>().len() != ids.len()
            || ids.is_empty()
        {
            return Ok(HashMap::new());
        }
        let mut tx = self.pool.begin_with("BEGIN READ ONLY").await?;
        sqlx::query(
            "SELECT set_config('statement_timeout','2s',true),
                    set_config('lock_timeout','75ms',true),
                    set_config('transaction_timeout','2500ms',true)",
        )
        .execute(&mut *tx)
        .await?;
        let rows = sqlx::query_as::<_, (i64, i64)>(concat!(
            "SELECT b.id,",
            opens_today_sql!(),
            " FROM books b
             WHERE b.id=ANY($2::bigint[])
               AND NOT b.is_deleted AND NOT b.admin_hold
               AND EXISTS (SELECT 1 FROM book_members m WHERE m.book_id=b.id
                 AND m.user_id=$1 AND m.is_active
                 AND ((m.role='owner' AND b.owner_user_id=$1)
                      OR ($3 AND m.role IN ('translator','moderator'))))"
        ))
        .bind(actor)
        .bind(ids)
        .bind(workspace)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(rows.into_iter().collect())
    }

    /// Use the same counters and UTC day as the detailed statistics page.
    /// No access to individual votes, reader identities or chapter text.
    pub async fn owner_card_summaries(
        &self,
        actor: i64,
        ids: &[i64],
    ) -> Result<HashMap<i64, OwnerCardReading>, sqlx::Error> {
        self.card_summaries(actor, ids, false).await
    }

    pub async fn workspace_card_summaries(
        &self,
        actor: i64,
        ids: &[i64],
    ) -> Result<HashMap<i64, OwnerCardReading>, sqlx::Error> {
        self.card_summaries(actor, ids, true).await
    }

    async fn card_summaries(
        &self,
        actor: i64,
        ids: &[i64],
        workspace: bool,
    ) -> Result<HashMap<i64, OwnerCardReading>, sqlx::Error> {
        if actor <= 0
            || ids.len() > 100
            || ids.iter().any(|id| *id <= 0)
            || ids.iter().copied().collect::<HashSet<_>>().len() != ids.len()
            || ids.is_empty()
        {
            return Ok(HashMap::new());
        }
        let mut tx = self.pool.begin_with("BEGIN READ ONLY").await?;
        sqlx::query(
            "SELECT set_config('statement_timeout','750ms',true),
                    set_config('lock_timeout','75ms',true),
                    set_config('transaction_timeout','1s',true)",
        )
        .execute(&mut *tx)
        .await?;
        let rows = sqlx::query_as::<_, SummaryRow>(concat!(
            "SELECT b.id,", opens_today_sql!(), ",
               (SELECT count(*) FROM chapter_thanks t WHERE t.book_id=b.id) AS thanks,
               r.work_sum,r.work_votes,r.translation_sum,r.translation_votes
             FROM books b
             CROSS JOIN LATERAL (
                 SELECT COALESCE(sum(rating::bigint) FILTER (WHERE rating_kind='work'),0)::bigint AS work_sum,
                        count(*) FILTER (WHERE rating_kind='work') AS work_votes,
                        COALESCE(sum(rating::bigint) FILTER (WHERE rating_kind='translation'),0)::bigint AS translation_sum,
                        count(*) FILTER (WHERE rating_kind='translation') AS translation_votes
                 FROM user_book_star_ratings WHERE book_id=b.id
             ) r
             WHERE b.id=ANY($2::bigint[])
               AND NOT b.is_deleted AND NOT b.admin_hold
               AND EXISTS (SELECT 1 FROM book_members m WHERE m.book_id=b.id
                 AND m.user_id=$1 AND m.is_active
                 AND ((m.role='owner' AND b.owner_user_id=$1)
                      OR ($3 AND m.role IN ('translator','moderator'))))",
        ))
        .bind(actor)
        .bind(ids)
        .bind(workspace)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                (
                    r.id,
                    OwnerCardReading {
                        opens_today: r.opens_today,
                        thanks: r.thanks,
                        work: RatingStat {
                            sum: r.work_sum,
                            votes: r.work_votes,
                        },
                        translation: RatingStat {
                            sum: r.translation_sum,
                            votes: r.translation_votes,
                        },
                    },
                )
            })
            .collect())
    }
}
