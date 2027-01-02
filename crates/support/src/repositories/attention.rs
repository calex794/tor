//! Read-only administrative inbox and pending-reply projection.
use super::postgres::{unavailable, PgSupport};
use crate::domain::{Chat, SupportError};
use sqlx::{Postgres, Transaction};

pub struct InboxRow {
    pub chat: Chat,
    pub awaiting_reply: bool,
}

pub struct InboxPage {
    pub rows: Vec<InboxRow>,
    pub awaiting: i64,
}

// IDs, not wall-clock order, decide whether an explicit reopen happened
// after the latest staff reply. Both audit events are allocated under the
// existing conversation lock; a new requester message always needs a reply.
// An expired or closed conversation never contributes to the attention count.
macro_rules! eligible_sql {
    () => {
        r#"
WITH reopened AS (
    SELECT resource_id,after_revision,max(audit_id) AS audit_id
    FROM admin_action_audit
    WHERE action='support.reopen' AND resource_type='support_conversation'
      AND outcome='success'
    GROUP BY resource_id,after_revision
), eligible AS (
    SELECT c.id,c.requester_user_id,c.guest_alias,c.status_revision,
           c.status='closed' AS is_closed,m.id AS last_id,m.created_at AS activity,
           (c.status='open' AND (
                m.sender_kind IN ('guest','user')
                OR (r.audit_id IS NOT NULL AND reply.audit_id IS NOT NULL
                    AND r.audit_id>reply.audit_id)
           )) AS awaiting_reply
    FROM support_conversations c
    JOIN LATERAL (
        SELECT id,sender_kind,created_at FROM support_messages
        WHERE conversation_id=c.id ORDER BY id DESC LIMIT 1
    ) m ON TRUE
    LEFT JOIN reopened r ON r.resource_id=c.id AND r.after_revision=c.status_revision
    LEFT JOIN admin_action_audit reply ON reply.resource_id=m.id
        AND reply.action='support.reply' AND reply.outcome='success'
        AND m.sender_kind='admin'
    WHERE c.expires_at IS NULL OR c.expires_at>now()
)
"#
    };
}

async fn authorized(
    tx: &mut Transaction<'_, Postgres>,
    digest: &[u8; 32],
) -> Result<i64, SupportError> {
    sqlx::query("SET LOCAL statement_timeout = '700ms'")
        .execute(&mut **tx)
        .await
        .map_err(unavailable)?;
    sqlx::query("SET LOCAL lock_timeout = '200ms'")
        .execute(&mut **tx)
        .await
        .map_err(unavailable)?;
    sqlx::query_scalar(
        "SELECT u.id FROM sessions s
         JOIN users u ON u.id=s.user_id
         JOIN account_roles r ON r.user_id=u.id
         WHERE s.token_hash=$1 AND s.revoked_at IS NULL AND s.expires_at>now()
           AND u.account_state='active' AND r.role='administrator' AND r.is_active
         FOR SHARE OF s,u,r",
    )
    .bind(digest.as_slice())
    .fetch_optional(&mut **tx)
    .await
    .map_err(unavailable)?
    .ok_or(SupportError::Denied)
}

async fn awaiting_count(tx: &mut Transaction<'_, Postgres>) -> Result<i64, SupportError> {
    const SQL: &str = concat!(
        eligible_sql!(),
        " SELECT count(*) FROM eligible WHERE awaiting_reply"
    );
    sqlx::query_scalar(SQL)
        .fetch_one(&mut **tx)
        .await
        .map_err(unavailable)
}

impl PgSupport {
    /// Count tickets, not messages or per-administrator read cursors.
    pub async fn admin_attention(&self, digest: &[u8; 32]) -> Result<i64, SupportError> {
        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        authorized(&mut tx, digest).await?;
        let count = awaiting_count(&mut tx).await?;
        tx.commit().await.map_err(unavailable)?;
        Ok(count)
    }

    /// The exact requester filter and keyset are applied before fetching previews.
    /// No guest capability or private-mail data is returned.
    pub async fn admin_inbox(
        &self,
        digest: &[u8; 32],
        requester: Option<i64>,
        before: Option<i64>,
        state: &str,
        limit: u16,
    ) -> Result<InboxPage, SupportError> {
        if requester.is_some_and(|id| id <= 0)
            || before.is_some_and(|id| id <= 0)
            || !matches!(state, "all" | "waiting" | "answered" | "closed")
            || !(1..=100).contains(&limit)
        {
            return Err(SupportError::Invalid);
        }
        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
        let actor = authorized(&mut tx, digest).await?;
        let awaiting = awaiting_count(&mut tx).await?;
        const SQL: &str = concat!(
            eligible_sql!(),
            ", filtered AS (
                SELECT * FROM eligible
                WHERE ($1::bigint IS NULL OR requester_user_id=$1)
                  AND ($2='all' OR ($2='waiting' AND awaiting_reply)
                    OR ($2='answered' AND NOT is_closed AND NOT awaiting_reply)
                    OR ($2='closed' AND is_closed))
             ), page AS (
                SELECT * FROM filtered
                WHERE $3::bigint IS NULL OR (awaiting_reply,activity,id)<
                    (SELECT awaiting_reply,activity,id FROM filtered WHERE id=$3)
                ORDER BY awaiting_reply DESC,activity DESC,id DESC LIMIT $4
             )
             SELECT p.id,p.requester_user_id,p.guest_alias,p.last_id,left(m.body,140),
                    (r.last_message_id IS NULL OR p.last_id>r.last_message_id),
                    p.is_closed,p.status_revision,p.awaiting_reply
             FROM page p JOIN support_messages m ON m.id=p.last_id
             LEFT JOIN support_admin_reads r ON r.conversation_id=p.id AND r.admin_user_id=$5
             ORDER BY p.awaiting_reply DESC,p.activity DESC,p.id DESC"
        );
        let rows = sqlx::query_as::<
            _,
            (i64, Option<i64>, String, i64, String, bool, bool, i64, bool),
        >(SQL)
        .bind(requester)
        .bind(state)
        .bind(before)
        .bind(i64::from(limit))
        .bind(actor)
        .fetch_all(&mut *tx)
        .await
        .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        Ok(InboxPage {
            awaiting,
            rows: rows
                .into_iter()
                .map(|r| InboxRow {
                    chat: Chat {
                        id: r.0,
                        requester_id: r.1,
                        guest_alias: r.2,
                        last_message_id: Some(r.3),
                        last_message_preview: r.4,
                        unread: r.5,
                        is_closed: r.6,
                        status_revision: r.7,
                    },
                    awaiting_reply: r.8,
                })
                .collect(),
        })
    }
}
