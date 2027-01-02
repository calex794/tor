//! Account-scoped direct message history using the same immutable E-08 audit.
use super::{authorize, record, unavailable, AdminDirectMessage, PgAdminMail};
use crate::domain::MailError;

impl PgAdminMail {
    /// The selected account must participate in this conversation. Check
    /// membership and fetch messages inside one live-role locked transaction.
    /// Never change read markers or grant membership to the administrator.
    pub async fn account_messages(
        &self,
        digest: &[u8; 32],
        user_id: i64,
        conversation_id: i64,
        before: Option<i64>,
        limit: u16,
    ) -> Result<Vec<AdminDirectMessage>, MailError> {
        if user_id <= 0
            || conversation_id <= 0
            || before.is_some_and(|id| id <= 0)
            || !(1..=50).contains(&limit)
        {
            return Err(MailError::Invalid);
        }
        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        sqlx::query("SET LOCAL statement_timeout = '1500ms'")
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
        sqlx::query("SET LOCAL lock_timeout = '250ms'")
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
        let admin = authorize(&mut tx, digest).await?;
        let exists: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM social_conversations
             WHERE id=$1 AND $2 IN (user_low,user_high) FOR SHARE",
        )
        .bind(conversation_id)
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        if exists.is_none() {
            return Err(MailError::NotFound);
        }
        let mut rows = sqlx::query_as::<_, (i64, i64, String, String)>(
            "SELECT m.id,m.sender_id,
                    COALESCE('@'||s.handle,
                      CASE WHEN strpos(lower(u.display_name),u.email_normalized)=0
                           THEN u.display_name END,'Пользователь'),m.body
             FROM social_messages m JOIN users u ON u.id=m.sender_id
             LEFT JOIN account_settings s ON s.user_id=u.id
             WHERE m.conversation_id=$1
               AND ($2::bigint IS NULL OR m.id<$2)
             ORDER BY m.id DESC LIMIT $3",
        )
        .bind(conversation_id)
        .bind(before)
        .bind(i64::from(limit))
        .fetch_all(&mut *tx)
        .await
        .map_err(unavailable)?;
        record(
            &mut tx,
            admin,
            "read_direct_conversation",
            None,
            Some(conversation_id),
            rows.len(),
        )
        .await?;
        tx.commit().await.map_err(unavailable)?;
        rows.reverse();
        Ok(rows
            .into_iter()
            .map(|(id, sender_id, sender_name, body)| AdminDirectMessage {
                id,
                sender_id,
                sender_name,
                body,
            })
            .collect())
    }
}
