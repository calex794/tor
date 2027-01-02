//! E-03: recipient verification against visible users and current discussion.
use crate::domain::mentions::MentionKey;
use sqlx::PgPool;

#[derive(Clone)]
pub struct PgMentions {
    pool: PgPool,
}

impl PgMentions {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Resolve current account profile handles, never an abandoned parallel
    /// handle registry. Only visible participants of this book may be resolved. Friend discovery needs the later A-line relationship contract.
    pub async fn verified_candidates(
        &self,
        book_id: i64,
        keys: &[MentionKey],
    ) -> Result<Vec<(MentionKey, i64)>, sqlx::Error> {
        // Keep the first 100 input tokens (including invalid ones), and
        // preserve duplicates and input order, not database row order.
        let mut selected = Vec::new();
        let mut ids = Vec::new();
        let mut handles = Vec::new();
        for key in keys.iter().take(100) {
            let (id, handle) = match key {
                MentionKey::User(id) if *id > 0 => (*id, ""),
                MentionKey::Handle(handle) => (0, handle.as_str()),
                _ => continue,
            };
            selected.push(key);
            ids.push(id);
            handles.push(handle);
        }
        if selected.is_empty() {
            return Ok(Vec::new());
        }
        // Ordinality maps either namespace back to the original token.
        let rows = sqlx::query_as::<_, (i64, i64)>(
            "SELECT i.ordinal,u.id
             FROM unnest($2::bigint[],$3::text[]) WITH ORDINALITY
                  AS i(user_id,handle,ordinal)
             LEFT JOIN account_settings h ON i.user_id=0 AND h.handle=i.handle
             JOIN users u ON u.id=CASE WHEN i.user_id>0 THEN i.user_id ELSE h.user_id END
             WHERE EXISTS (
               SELECT 1 FROM discussion_comments c
               JOIN books b ON b.id=c.book_id
               WHERE c.book_id=$1 AND c.author_user_id=u.id
                 AND c.visibility='visible' AND b.visibility='public'
                 AND NOT b.admin_hold AND NOT b.is_deleted
             )
             ORDER BY i.ordinal",
        )
        .bind(book_id)
        .bind(&ids)
        .bind(&handles)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|(ordinal, id)| {
                let key = ordinal
                    .checked_sub(1)
                    .and_then(|index| usize::try_from(index).ok())
                    .and_then(|index| selected.get(index))
                    .ok_or_else(|| sqlx::Error::Protocol("invalid mention ordinal".into()))?;
                Ok(((**key).clone(), id))
            })
            .collect()
    }

    /// A separate, explicitly private discovery query. Never list arbitrary users.
    pub async fn discover_participants(
        &self,
        actor_id: i64,
        book_id: i64,
        query: &str,
    ) -> Result<Vec<(i64, String)>, sqlx::Error> {
        if actor_id <= 0 || book_id <= 0 || query.len() < 2 || query.len() > 32 {
            return Ok(Vec::new());
        }
        sqlx::query_as::<_, (i64, String)>(
            "SELECT DISTINCT h.user_id,h.handle
             FROM account_settings h
             JOIN discussion_comments c ON c.author_user_id=h.user_id
             JOIN books b ON b.id=c.book_id
             WHERE c.book_id=$1 AND c.visibility='visible'
               AND b.visibility='public' AND NOT b.admin_hold AND NOT b.is_deleted
               AND h.user_id<>$2 AND h.handle LIKE $3
             ORDER BY h.handle LIMIT 20",
        )
        .bind(book_id)
        .bind(actor_id)
        .bind(format!("{}%", query.to_ascii_lowercase()))
        .fetch_all(&self.pool)
        .await
    }
}
