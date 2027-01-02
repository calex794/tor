//! H-04: own posted chapter-sale income, never gross buyer spending or balance.
use super::{CreatorFinanceError, PgCreatorFinance};
use sqlx::FromRow;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnerCardIncome {
    pub today_minor: i64,
    pub month_minor: i64,
}

/// Account-wide historical chapter-sale cohorts, independent of current Book roles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatorOverviewIncome {
    pub today_minor: i64,
    pub month_minor: i64,
    pub daily: Vec<(String, i64)>,
}

#[derive(FromRow)]
struct IncomeRow {
    id: i64,
    today_minor: i64,
    month_minor: i64,
}

impl PgCreatorFinance {
    /// Same recipient-only net sale-cohort accounting as the card projection.
    /// No history or revoked session yields None, not a fictional author graph.
    pub async fn overview_income(
        &self,
        actor: i64,
        digest: &[u8; 32],
        days: u16,
    ) -> Result<Option<CreatorOverviewIncome>, CreatorFinanceError> {
        if actor <= 0 || !matches!(days, 7 | 14 | 30 | 90) {
            return Err(CreatorFinanceError::Invalid);
        }
        let mut tx = self.pool.begin_with("BEGIN READ ONLY").await
            .map_err(|_| CreatorFinanceError::Unavailable)?;
        sqlx::query("SET LOCAL statement_timeout = '200ms'")
            .execute(&mut *tx).await.map_err(|_| CreatorFinanceError::Unavailable)?;
        let rows = sqlx::query_as::<_, (String, i64, i64, i64)>(
            "WITH actor AS MATERIALIZED (
                 SELECT u.id FROM users u JOIN sessions s ON s.user_id=u.id
                 WHERE u.id=$1 AND u.account_state='active'
                   AND s.token_hash=$2 AND s.revoked_at IS NULL AND s.expires_at>now()
                   AND EXISTS (SELECT 1 FROM finance_creator_earnings h
                       WHERE h.user_id=u.id AND h.origin_type='chapter_purchase')
             ), period AS (
                 SELECT (now() AT TIME ZONE 'UTC')::date AS today,
                        date_trunc('month',now() AT TIME ZONE 'UTC')::date AS month_start,
                        (now() AT TIME ZONE 'UTC')::date-($3::int-1) AS graph_start
             ), income AS (
                 SELECT (e.created_at AT TIME ZONE 'UTC')::date AS day,
                        sum(e.amount_minor-COALESCE(r.amount_minor,0)-COALESCE(s.amount_minor,0)) AS minor
                 FROM finance_creator_earnings e JOIN actor a ON a.id=e.user_id
                 JOIN finance_chapter_postings p ON p.purchase_id=e.purchase_id
                 CROSS JOIN period
                 LEFT JOIN finance_direct_refund_creator_reversals r
                   ON r.purchase_id=e.purchase_id AND r.user_id=e.user_id
                 LEFT JOIN finance_direct_swap_creator_reversals s
                   ON s.source_purchase_id=e.purchase_id AND s.user_id=e.user_id
                 WHERE e.origin_type='chapter_purchase'
                   AND e.created_at>=((LEAST(period.month_start,period.graph_start))::timestamp AT TIME ZONE 'UTC')
                   AND e.created_at<=now()
                 GROUP BY (e.created_at AT TIME ZONE 'UTC')::date
             ), totals AS (
                 SELECT COALESCE(sum(i.minor) FILTER (WHERE i.day=period.today),0)::bigint AS today_minor,
                        COALESCE(sum(i.minor) FILTER (WHERE i.day>=period.month_start),0)::bigint AS month_minor
                 FROM period LEFT JOIN income i ON TRUE
             )
             SELECT to_char(d.day,'YYYY-MM-DD'),COALESCE(i.minor,0)::bigint,
                    totals.today_minor,totals.month_minor
             FROM actor CROSS JOIN period CROSS JOIN totals
             CROSS JOIN LATERAL generate_series(period.graph_start::timestamp,
                                                 period.today::timestamp,interval '1 day') d(day)
             LEFT JOIN income i ON i.day=d.day::date
             ORDER BY d.day",
        )
        .bind(actor)
        .bind(digest.as_slice())
        .bind(i32::from(days))
        .fetch_all(&mut *tx).await.map_err(|_| CreatorFinanceError::Unavailable)?;
        tx.commit().await.map_err(|_| CreatorFinanceError::Unavailable)?;
        let Some(first) = rows.first() else {
            return Ok(None);
        };
        if rows.len() != usize::from(days) {
            return Err(CreatorFinanceError::Unavailable);
        }
        let (today_minor, month_minor) = (first.2, first.3);
        Ok(Some(CreatorOverviewIncome {
            today_minor,
            month_minor,
            daily: rows.into_iter().map(|(day, minor, _, _)| (day, minor)).collect(),
        }))
    }

    /// Calendar UTC sale cohorts, after actual refunds and swap reversals.
    /// Wallet settlement is NOT subtracted: it moves, rather than cancels,
    /// earnings. This is not mature payout capacity or forecast income.
    pub async fn owner_card_income(
        &self,
        actor: i64,
        ids: &[i64],
    ) -> Result<HashMap<i64, OwnerCardIncome>, CreatorFinanceError> {
        self.read_owner_income(actor, ids, false, false).await
    }

    /// Rank by the same net month income used by cards, in one query.
    pub async fn owner_order_income(
        &self,
        actor: i64,
        ids: &[i64],
    ) -> Result<HashMap<i64, i64>, CreatorFinanceError> {
        Ok(self
            .read_owner_income(actor, ids, true, false)
            .await?
            .into_iter()
            .map(|(id, income)| (id, income.month_minor))
            .collect())
    }

    /// Only the actor's own current-period earnings, never another payee.
    /// No row for a collaborator without a current share or recorded income.
    pub async fn workspace_card_income(
        &self,
        actor: i64,
        ids: &[i64],
    ) -> Result<HashMap<i64, OwnerCardIncome>, CreatorFinanceError> {
        self.read_owner_income(actor, ids, false, true).await
    }

    pub async fn workspace_order_income(
        &self,
        actor: i64,
        ids: &[i64],
    ) -> Result<HashMap<i64, i64>, CreatorFinanceError> {
        Ok(self
            .read_owner_income(actor, ids, true, true)
            .await?
            .into_iter()
            .map(|(id, income)| (id, income.month_minor))
            .collect())
    }

    async fn read_owner_income(
        &self,
        actor: i64,
        ids: &[i64],
        ranking: bool,
        workspace: bool,
    ) -> Result<HashMap<i64, OwnerCardIncome>, CreatorFinanceError> {
        let limit = if ranking { 16_384 } else { 100 };
        if actor <= 0
            || ids.len() > limit
            || ids.iter().any(|id| *id <= 0)
            || ids.iter().copied().collect::<HashSet<_>>().len() != ids.len()
        {
            return Err(CreatorFinanceError::Invalid);
        }
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut tx = self
            .pool
            .begin_with("BEGIN READ ONLY")
            .await
            .map_err(|_| CreatorFinanceError::Unavailable)?;
        sqlx::query(
            "SELECT set_config('statement_timeout',$1,true),
                    set_config('lock_timeout','75ms',true),
                    set_config('transaction_timeout',$2,true)",
        )
        .bind(if ranking { "2s" } else { "750ms" })
        .bind(if ranking { "2500ms" } else { "1s" })
        .execute(&mut *tx)
        .await
        .map_err(|_| CreatorFinanceError::Unavailable)?;
        let rows = sqlx::query_as::<_, IncomeRow>(
            "WITH scope AS (
                 SELECT b.id,(m.role='owner') AS is_owner,m.share_percent
                 FROM books b JOIN book_members m ON m.book_id=b.id
                 WHERE b.id=ANY($2::bigint[])
                   AND NOT b.is_deleted AND NOT b.admin_hold
                   AND m.user_id=$1 AND m.is_active
                   AND ((m.role='owner' AND b.owner_user_id=$1)
                        OR ($3 AND m.role IN ('translator','moderator')))
             ), period AS (
                 SELECT date_trunc('month',now() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC' AS month_start,
                        date_trunc('day',now() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC' AS day_start
             ), income AS (
                 SELECT p.book_id,
                        sum(e.amount_minor-COALESCE(r.amount_minor,0)-COALESCE(s.amount_minor,0))
                            FILTER (WHERE e.created_at>=period.day_start) AS today_minor,
                        sum(e.amount_minor-COALESCE(r.amount_minor,0)-COALESCE(s.amount_minor,0)) AS month_minor
                 FROM finance_creator_earnings e
                 JOIN finance_chapter_postings p ON p.purchase_id=e.purchase_id
                 JOIN scope b ON b.id=p.book_id
                 CROSS JOIN period
                 LEFT JOIN finance_direct_refund_creator_reversals r
                   ON r.purchase_id=e.purchase_id AND r.user_id=e.user_id
                 LEFT JOIN finance_direct_swap_creator_reversals s
                   ON s.source_purchase_id=e.purchase_id AND s.user_id=e.user_id
                 WHERE e.user_id=$1 AND e.origin_type='chapter_purchase'
                   AND e.created_at>=period.month_start AND e.created_at<=now()
                 GROUP BY p.book_id
             )
             SELECT b.id,COALESCE(i.today_minor,0)::bigint AS today_minor,
                    COALESCE(i.month_minor,0)::bigint AS month_minor
             FROM scope b LEFT JOIN income i ON i.book_id=b.id
             WHERE b.is_owner OR b.share_percent>0 OR i.book_id IS NOT NULL",
        )
        .bind(actor)
        .bind(ids)
        .bind(workspace)
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| CreatorFinanceError::Unavailable)?;
        tx.commit()
            .await
            .map_err(|_| CreatorFinanceError::Unavailable)?;
        Ok(rows
            .into_iter()
            .map(|r| {
                (
                    r.id,
                    OwnerCardIncome {
                        today_minor: r.today_minor,
                        month_minor: r.month_minor,
                    },
                )
            })
            .collect())
    }
}
