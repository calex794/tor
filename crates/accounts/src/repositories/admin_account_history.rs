//! Read-only administrative account history. Never expose session UUIDs,
//! credentials, login IPs, message bodies or unrelated users' history.
use super::{
    PgAccounts,
    admin_users::{AdminUsersError, lock_administrator},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoryCursor {
    pub micros: i64,
    pub kind: i16,
    pub id: i64,
}

impl HistoryCursor {
    pub fn valid(self) -> bool {
        self.micros > 0 && (1..=3).contains(&self.kind) && self.id > 0
    }
}

#[derive(sqlx::FromRow)]
pub struct AccountHistoryEvent {
    pub kind: i16,
    pub id: i64,
    pub micros: i64,
    pub time_msk: String,
    pub actor_id: i64,
    pub actor_name: Option<String>,
    pub actor_exists: bool,
    pub operation: String,
    pub value: String,
    pub affected: Option<i64>,
}

pub struct AccountHistoryPage {
    pub rows: Vec<AccountHistoryEvent>,
    pub next: Option<HistoryCursor>,
}

impl PgAccounts {
    /// Each source is scoped to the exact target before the union.
    /// No history is reconstructed from current role/permission values.
    pub async fn administrator_account_history(
        &self,
        digest: &[u8; 32],
        target: i64,
        before: Option<HistoryCursor>,
    ) -> Result<AccountHistoryPage, AdminUsersError> {
        if target <= 0 || before.is_some_and(|cursor| !cursor.valid()) {
            return Err(AdminUsersError::Invalid);
        }
        let mut tx = self.pool().begin().await?;
        sqlx::query("SET LOCAL statement_timeout = '700ms'")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL lock_timeout = '250ms'")
            .execute(&mut *tx)
            .await?;
        lock_administrator(&mut tx, digest).await?;
        let mut rows: Vec<AccountHistoryEvent> = sqlx::query_as(HISTORY_SQL)
            .bind(target)
            .bind(before.map(|cursor| cursor.micros))
            .bind(before.map(|cursor| cursor.kind))
            .bind(before.map(|cursor| cursor.id))
            .fetch_all(&mut *tx)
            .await?;
        tx.commit().await?;
        let more = rows.len() > 30;
        rows.truncate(30);
        let next = if more {
            rows.last().map(|event| HistoryCursor {
                micros: event.micros,
                kind: event.kind,
                id: event.id,
            })
        } else {
            None
        };
        Ok(AccountHistoryPage { rows, next })
    }
}

const HISTORY_SQL: &str = r#"
WITH events AS (
    SELECT 1::smallint AS kind,id,created_at,changed_by AS actor_id,
           role AS operation,value,NULL::bigint AS affected
    FROM account_role_events WHERE user_id=$1
    UNION ALL
    SELECT 2::smallint,id,created_at,changed_by,'book_creation',
           CASE WHEN enabled THEN 'granted' ELSE 'revoked' END,NULL::bigint
    FROM account_book_creation_events WHERE user_id=$1
    UNION ALL
    SELECT 3::smallint,id,created_at,administrator_user_id,'session_revocation',
           CASE WHEN selected_session_id IS NULL THEN 'all' ELSE 'single' END,revoked_count
    FROM account_admin_session_revocation_events WHERE target_user_id=$1
), keyed AS (
    SELECT e.*,floor(extract(epoch FROM e.created_at)*1000000)::bigint AS micros
    FROM events e
), page AS (
    SELECT * FROM keyed
    WHERE $2::bigint IS NULL OR (micros,kind,id)<($2,$3::smallint,$4::bigint)
    ORDER BY micros DESC,kind DESC,id DESC LIMIT 31
)
SELECT p.kind,p.id,p.micros,p.actor_id,p.operation,p.value,p.affected,
       to_char(p.created_at AT TIME ZONE 'Europe/Moscow','YYYY-MM-DD HH24:MI:SS') AS time_msk,
       u.id IS NOT NULL AS actor_exists,
       COALESCE('@'||s.handle,
           CASE WHEN strpos(lower(u.display_name),u.email_normalized)=0
                THEN u.display_name END) AS actor_name
FROM page p LEFT JOIN users u ON u.id=p.actor_id
LEFT JOIN account_settings s ON s.user_id=u.id
ORDER BY p.micros DESC,p.kind DESC,p.id DESC
"#;
