//! ADMIN-REDESIGN 05c: terminal financial decisions, not a balance ledger.
use super::{PgRefundAdminReview, RefundAdminViewError};
use sqlx::FromRow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FinanceHistoryCursor {
    pub micros: i64,
    pub kind: i16,
    pub id: i64,
}

#[derive(Debug, FromRow)]
pub struct FinanceHistoryRow {
    pub kind: i16,
    pub id: i64,
    pub micros: i64,
    pub decided_utc: String,
    pub user_id: i64,
    pub actor_id: Option<i64>,
    pub reason: Option<String>,
    pub state: String,
    pub amount_minor: i64,
    pub posted_minor: Option<i64>,
    pub purchase_id: Option<i64>,
    pub support_id: Option<i64>,
}

#[derive(Debug)]
pub struct FinanceHistoryPage {
    pub rows: Vec<FinanceHistoryRow>,
    pub next: Option<FinanceHistoryCursor>,
    pub previous: Option<FinanceHistoryCursor>,
}

impl PgRefundAdminReview {
    /// Both sources are read in one snapshot under a live administrator lock.
    /// No wallet, entitlement, payout or financial decision is modified.
    pub async fn history(
        &self,
        session_digest: &[u8; 32],
        kind: Option<i16>,
        user_id: Option<i64>,
        before: Option<FinanceHistoryCursor>,
        after: Option<FinanceHistoryCursor>,
    ) -> Result<FinanceHistoryPage, RefundAdminViewError> {
        let anchor = before.or(after);
        if (before.is_some() && after.is_some())
            || kind.is_some_and(|value| !matches!(value, 1 | 2))
            || user_id.is_some_and(|id| id <= 0)
            || anchor.is_some_and(|cursor| {
                cursor.micros <= 0
                    || cursor.id <= 0
                    || !matches!(cursor.kind, 1 | 2)
                    || kind.is_some_and(|value| value != cursor.kind)
            })
        {
            return Err(RefundAdminViewError::InvalidCursor);
        }
        let unavailable = |_| RefundAdminViewError::Unavailable;
        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        sqlx::query("SET LOCAL statement_timeout = '1500ms'")
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
        sqlx::query("SET LOCAL lock_timeout = '250ms'")
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
        let administrator: Option<i64> = sqlx::query_scalar(
            "SELECT u.id FROM sessions s
             JOIN users u ON u.id=s.user_id
             JOIN account_roles a ON a.user_id=u.id
             WHERE s.token_hash=$1 AND s.revoked_at IS NULL
               AND s.expires_at>clock_timestamp() AND u.account_state='active'
               AND a.role='administrator' AND a.is_active
             FOR SHARE OF s,u,a",
        )
        .bind(session_digest.as_slice())
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        let administrator = administrator.ok_or(RefundAdminViewError::NotFound)?;
        macro_rules! page_sql {
            ($order:literal) => {
                concat!(
                    "WITH decisions AS (
                SELECT 1::smallint AS kind,q.id,
                    (extract(epoch FROM q.decided_at)*1000000)::bigint AS micros,
                    to_char(q.decided_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI') AS decided_utc,
                    q.user_id,q.decision_actor_id AS actor_id,q.decision_reason AS reason,
                    q.state,p.amount_minor,f.amount_minor AS posted_minor,
                    q.purchase_id,s.support_conversation_id AS support_id
                FROM finance_direct_refund_requests q
                JOIN chapter_purchase_facts p ON p.id=q.purchase_id AND p.user_id=q.user_id
                LEFT JOIN finance_direct_refund_postings f
                  ON f.request_id=q.id AND f.purchase_id=q.purchase_id AND f.buyer_user_id=q.user_id
                LEFT JOIN finance_support_refund_intents s
                  ON s.request_id=q.id AND s.purchase_id=q.purchase_id AND s.buyer_user_id=q.user_id
                WHERE ($1::smallint IS NULL OR $1=1)
                  AND ($2::bigint IS NULL OR q.user_id=$2)
                  AND q.state IN ('approved','rejected') AND q.decided_at IS NOT NULL
                UNION ALL
                SELECT 2::smallint,r.id,
                    (extract(epoch FROM r.decided_at)*1000000)::bigint,
                    to_char(r.decided_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI'),
                    r.user_id,r.decision_actor_id,r.decision_reason,r.state,
                    r.amount_minor,p.amount_minor,NULL::bigint,NULL::bigint
                FROM finance_creator_payout_requests r
                LEFT JOIN finance_creator_payout_postings p
                  ON p.payout_request_id=r.id AND p.recipient_user_id=r.user_id
                WHERE ($1::smallint IS NULL OR $1=2)
                  AND ($2::bigint IS NULL OR r.user_id=$2)
                  AND r.state IN ('posted','rejected') AND r.decided_at IS NOT NULL
             )
             SELECT * FROM decisions
             WHERE $3::bigint IS NULL",
                    $order
                )
            };
        }
        let sql = if after.is_some() {
            page_sql!(" OR (micros,kind,id)>($3,$4::smallint,$5::bigint)
                ORDER BY micros ASC,kind ASC,id ASC LIMIT 31")
        } else {
            page_sql!(" OR (micros,kind,id)<($3,$4::smallint,$5::bigint)
                ORDER BY micros DESC,kind DESC,id DESC LIMIT 31")
        };
        let mut rows: Vec<FinanceHistoryRow> = sqlx::query_as(sql)
            .bind(kind)
            .bind(user_id)
            .bind(anchor.map(|cursor| cursor.micros))
            .bind(anchor.map(|cursor| cursor.kind))
            .bind(anchor.map(|cursor| cursor.id))
        .fetch_all(&mut *tx)
        .await
        .map_err(unavailable)?;

        let lookahead = rows.len() > 30;
        let has_more = after.is_some() || lookahead;
        let has_previous = if after.is_some() {
            lookahead
        } else {
            before.is_some()
        };
        rows.truncate(30);
        if after.is_some() {
            rows.reverse();
        }
        let refund_count = rows.iter().filter(|row| row.kind == 1).count() as i32;
        // Reuse both existing immutable read audits. before_id is NULL:
        // the composite history cursor is not a refund request ID.
        if kind != Some(2) {
            sqlx::query(
                "INSERT INTO finance_direct_refund_admin_access_audit
                 (admin_user_id,action,before_id,result_count)
                 VALUES($1,'list_refunds',NULL,$2)",
            )
            .bind(administrator)
            .bind(refund_count)
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
        }
        if kind != Some(1) {
            sqlx::query(
                "INSERT INTO finance_creator_payout_admin_audit
                 (admin_user_id,action) VALUES($1,'list_requests')",
            )
            .bind(administrator)
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
        }
        tx.commit().await.map_err(unavailable)?;

        let next = if has_more {
            rows.last().map(|row| FinanceHistoryCursor {
                micros: row.micros,
                kind: row.kind,
                id: row.id,
            })
        } else {
            None
        };
        let previous = if has_previous {
            rows.first().map(|row| FinanceHistoryCursor {
                micros: row.micros,
                kind: row.kind,
                id: row.id,
            })
        } else {
            None
        };
        Ok(FinanceHistoryPage {
            rows,
            next,
            previous,
        })
    }
}
