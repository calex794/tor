//! H-04: own posted chapter-sale income, never gross buyer spending or balance.
use super::{CreatorFinanceError, PgCreatorFinance};
use sqlx::FromRow;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnerCardIncome {
    pub today_minor: i64,
    pub month_minor: i64,
}

#[derive(FromRow)]
struct IncomeRow {
    id: i64,
    today_minor: i64,
    month_minor: i64,
}

impl PgCreatorFinance {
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
