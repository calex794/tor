//! S036: read-only administrator review of refund requests.
//! An active site administrator is verified from the opaque A session in the
//! same transaction that persists the immutable read audit. No refunds or
//! entitlement changes are possible through this repository.
use sqlx::{PgPool, Row};

mod history;
pub use history::{FinanceHistoryCursor, FinanceHistoryPage, FinanceHistoryRow};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdminRefundRequest {
    pub id: i64,
    pub purchase_id: i64,
    pub buyer_user_id: i64,
    pub buyer_name: String,
    pub book_title: String,
    pub chapter_title: String,
    pub amount_minor: i64,
    pub reason: String,
    pub state: String,
    pub revision: i64,
    pub policy_version: Option<String>,
    pub deadline_utc: Option<String>,
    pub created_utc: String,
    pub first_exposed: bool,
    pub revoked: bool,
    pub support_conversation_id: Option<i64>,
    pub support_owned: bool,
    pub decision_actor_id: Option<i64>,
    pub decision_reason: Option<String>,
    pub decided_utc: Option<String>,
}

#[derive(Debug)]
pub struct AdminRefundPage {
    pub requests: Vec<AdminRefundRequest>,
    pub has_more: bool,
    pub has_previous: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefundAdminViewError {
    InvalidCursor,
    NotFound,
    Unavailable,
}

#[derive(Clone)]
pub struct PgRefundAdminReview {
    pool: PgPool,
}

impl PgRefundAdminReview {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Uses a DB-verified live session and administrator role, never an actor
    /// supplied by the browser. The role and session stay locked until the
    /// audit INSERT and COMMIT succeed. A failed audit yields no read result.
    pub async fn recent(
        &self,
        session_digest: &[u8; 32],
        before: Option<i64>,
    ) -> Result<Vec<AdminRefundRequest>, RefundAdminViewError> {
        Ok(self
            .filtered(session_digest, before, None, None, None)
            .await?
            .requests)
    }

    /// The filters are applied before the bounded keyset page. The old
    /// unfiltered recent() contract and immutable read audit remain intact.
    pub async fn filtered(
        &self,
        session_digest: &[u8; 32],
        before: Option<i64>,
        state: Option<&str>,
        purchase_id: Option<i64>,
        after: Option<i64>,
    ) -> Result<AdminRefundPage, RefundAdminViewError> {
        if (before.is_some() && after.is_some())
            || before.is_some_and(|id| id <= 0)
            || after.is_some_and(|id| id <= 0)
            || purchase_id.is_some_and(|id| id <= 0)
            || state.is_some_and(|value| {
                !matches!(value, "pending" | "processing" | "approved" | "rejected")
            })
        {
            return Err(RefundAdminViewError::InvalidCursor);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| RefundAdminViewError::Unavailable)?;
        sqlx::query("SET LOCAL statement_timeout = '1500ms'")
            .execute(&mut *tx)
            .await
            .map_err(|_| RefundAdminViewError::Unavailable)?;
        sqlx::query("SET LOCAL lock_timeout = '250ms'")
            .execute(&mut *tx)
            .await
            .map_err(|_| RefundAdminViewError::Unavailable)?;
        let administrator: Option<i64> = sqlx::query_scalar(
            "SELECT u.id FROM sessions s
             JOIN users u ON u.id=s.user_id
             JOIN account_roles a ON a.user_id=u.id
             WHERE s.token_hash=$1 AND s.revoked_at IS NULL
               AND s.expires_at>clock_timestamp()
               AND u.account_state='active'
               AND a.role='administrator' AND a.is_active
             FOR SHARE OF s,u,a",
        )
        .bind(session_digest.as_slice())
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| RefundAdminViewError::Unavailable)?;
        let administrator = administrator.ok_or(RefundAdminViewError::NotFound)?;

        // At most 30 returned rows; one extra establishes the next page.
        // Observations are NOT an approval eligibility decision.
        macro_rules! page_sql {
            ($order:literal) => {
                concat!(
                    "SELECT q.id,q.purchase_id,q.user_id AS buyer_user_id,
                    u.display_name AS buyer_name,b.title AS book_title,
                    c.title AS chapter_title,p.amount_minor,
                    q.reason,q.state,q.revision,p.refund_policy_version,
                    to_char(p.refund_deadline_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI')
                        AS deadline_utc,
                    to_char(q.created_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI')
                        AS created_utc,
                    EXISTS(SELECT 1 FROM chapter_purchase_first_exposures e
                           WHERE e.purchase_id=q.purchase_id) AS first_exposed,
                    EXISTS(SELECT 1 FROM chapter_purchase_revocations v
                           WHERE v.purchase_id=q.purchase_id) AS revoked,
                    si.support_conversation_id,
                    COALESCE(si.admin_user_id=$4,FALSE) AS support_owned,
                    q.decision_actor_id,q.decision_reason,
                    to_char(q.decided_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI')
                        AS decided_utc
             FROM finance_direct_refund_requests q
             JOIN chapter_purchase_facts p ON p.id=q.purchase_id AND p.user_id=q.user_id
             JOIN users u ON u.id=q.user_id
             JOIN chapters c ON c.id=p.chapter_id
             JOIN books b ON b.id=c.book_id
             LEFT JOIN finance_support_refund_intents si
               ON si.request_id=q.id AND si.purchase_id=q.purchase_id
                AND si.buyer_user_id=q.user_id
             WHERE ($1::bigint IS NULL OR q.id<$1)
               AND ($2::text IS NULL OR q.state=$2)
               AND ($3::bigint IS NULL OR q.purchase_id=$3)
               AND ($5::bigint IS NULL OR q.id>$5)",
                    $order
                )
            };
        }
        let sql = if after.is_some() {
            page_sql!(" ORDER BY q.id ASC LIMIT 31")
        } else {
            page_sql!(" ORDER BY q.id DESC LIMIT 31")
        };
        let mut rows = sqlx::query(sql)
        .bind(before)
        .bind(state)
        .bind(purchase_id)
        .bind(administrator)
        .bind(after)
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| RefundAdminViewError::Unavailable)?;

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
        let requests: Vec<AdminRefundRequest> = rows
            .into_iter()
            .map(|row| {
                Ok(AdminRefundRequest {
                    id: row
                        .try_get("id")
                        .map_err(|_| RefundAdminViewError::Unavailable)?,
                    purchase_id: row
                        .try_get("purchase_id")
                        .map_err(|_| RefundAdminViewError::Unavailable)?,
                    buyer_user_id: row
                        .try_get("buyer_user_id")
                        .map_err(|_| RefundAdminViewError::Unavailable)?,
                    buyer_name: row
                        .try_get("buyer_name")
                        .map_err(|_| RefundAdminViewError::Unavailable)?,
                    book_title: row
                        .try_get("book_title")
                        .map_err(|_| RefundAdminViewError::Unavailable)?,
                    chapter_title: row
                        .try_get("chapter_title")
                        .map_err(|_| RefundAdminViewError::Unavailable)?,
                    amount_minor: row
                        .try_get("amount_minor")
                        .map_err(|_| RefundAdminViewError::Unavailable)?,
                    reason: row
                        .try_get("reason")
                        .map_err(|_| RefundAdminViewError::Unavailable)?,
                    state: row
                        .try_get("state")
                        .map_err(|_| RefundAdminViewError::Unavailable)?,
                    revision: row
                        .try_get("revision")
                        .map_err(|_| RefundAdminViewError::Unavailable)?,
                    policy_version: row
                        .try_get("refund_policy_version")
                        .map_err(|_| RefundAdminViewError::Unavailable)?,
                    deadline_utc: row
                        .try_get("deadline_utc")
                        .map_err(|_| RefundAdminViewError::Unavailable)?,
                    created_utc: row
                        .try_get("created_utc")
                        .map_err(|_| RefundAdminViewError::Unavailable)?,
                    first_exposed: row
                        .try_get("first_exposed")
                        .map_err(|_| RefundAdminViewError::Unavailable)?,
                    revoked: row
                        .try_get("revoked")
                        .map_err(|_| RefundAdminViewError::Unavailable)?,
                    support_conversation_id: row
                        .try_get("support_conversation_id")
                        .map_err(|_| RefundAdminViewError::Unavailable)?,
                    support_owned: row
                        .try_get("support_owned")
                        .map_err(|_| RefundAdminViewError::Unavailable)?,
                    decision_actor_id: row
                        .try_get("decision_actor_id")
                        .map_err(|_| RefundAdminViewError::Unavailable)?,
                    decision_reason: row
                        .try_get("decision_reason")
                        .map_err(|_| RefundAdminViewError::Unavailable)?,
                    decided_utc: row
                        .try_get("decided_utc")
                        .map_err(|_| RefundAdminViewError::Unavailable)?,
                })
            })
            .collect::<Result<_, _>>()?;

        sqlx::query(
            "INSERT INTO finance_direct_refund_admin_access_audit
             (admin_user_id,action,before_id,result_count)
             VALUES($1,'list_refunds',$2,$3)",
        )
        .bind(administrator)
        .bind(before)
        .bind(i32::try_from(requests.len()).map_err(|_| RefundAdminViewError::Unavailable)?)
        .execute(&mut *tx)
        .await
        .map_err(|_| RefundAdminViewError::Unavailable)?;
        tx.commit()
            .await
            .map_err(|_| RefundAdminViewError::Unavailable)?;
        Ok(AdminRefundPage {
            requests,
            has_more,
            has_previous,
        })
    }
}
