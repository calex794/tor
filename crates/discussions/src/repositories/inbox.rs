//! E-03: a private projection of existing canonical comments, not another message store.
use super::public_book_comments::{ListCommentsError, ReceivedReply};
use sqlx::PgPool;

// Keep both list and aggregate under the identical live visibility policy.
macro_rules! visible_inbox {
    () => {
        r#"FROM discussion_comments reply
               LEFT JOIN discussion_comments parent ON parent.id=reply.parent_id
               JOIN books b ON b.id=reply.book_id
               JOIN users u ON u.id=$1 AND u.account_state='active'
               LEFT JOIN discussion_reply_reads seen
                 ON seen.recipient_user_id=$1 AND seen.reply_comment_id=reply.id
               LEFT JOIN discussion_comment_mentions mention
                 ON mention.comment_id=reply.id AND mention.recipient_user_id=$1
               WHERE (parent.author_user_id=$1 OR mention.recipient_user_id IS NOT NULL)
                 AND reply.author_user_id<>$1
                 AND (parent.id IS NULL OR parent.book_id=reply.book_id)
                 AND (parent.id IS NULL OR (parent.chapter_id IS NULL
                       AND parent.version_id IS NULL AND parent.visibility='visible'))
                 AND reply.chapter_id IS NULL AND reply.version_id IS NULL
                 AND reply.visibility='visible'
                 AND b.visibility='public' AND b.visibility_status='active'
                 AND NOT b.admin_hold AND NOT b.is_deleted
                 AND (b.access_level='basic'
                      OR (b.access_level='adult' AND u.adult_enabled)
                      OR (b.access_level='pro_adult' AND EXISTS (
                          SELECT 1 FROM user_level_grants age
                          WHERE age.user_id=u.id AND age.level='pro_adult' AND age.is_active))
                      OR EXISTS (
                          SELECT 1 FROM account_roles role
                          WHERE role.user_id=u.id AND role.role='administrator' AND role.is_active))"#
    };
}

#[derive(Debug, Eq, PartialEq)]
pub struct InboxEntry {
    pub reply: ReceivedReply,
    pub created_at: String,
    pub is_mention: bool,
}

#[derive(Clone)]
pub struct PgInbox {
    pool: PgPool,
}

impl PgInbox {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Same live age/visibility/recipient rules as the private inbox, without
    /// fetching titles or bodies. Stop counting at 100 for the sidebar.
    pub async fn unread_count_capped(&self, actor_id: i64) -> Result<u16, ListCommentsError> {
        if actor_id <= 0 {
            return Err(ListCommentsError::Invalid);
        }
        let count: i64 = sqlx::query_scalar(concat!(
            "SELECT count(*) FROM (SELECT reply.id ",
            visible_inbox!(),
            " AND seen.reply_comment_id IS NULL LIMIT 100) unread"
        ))
        .bind(actor_id)
        .fetch_one(&self.pool)
        .await
        .map_err(|_| ListCommentsError::Unavailable)?;
        u16::try_from(count).map_err(|_| ListCommentsError::Unavailable)
    }

    /// A recipient is derived only from the verified actor and the canonical parent.
    /// Every read rechecks visibility of both comments and the book; no body is read.
    /// Pending deletion hides a Book from public discovery, not this existing
    /// actor-scoped reply reference (NEwBOO private direct-view policy).
    pub async fn received(
        &self,
        actor_id: i64,
        after_id: Option<i64>,
        read: Option<bool>,
        limit: u16,
    ) -> Result<Vec<InboxEntry>, ListCommentsError> {
        if actor_id <= 0 || limit == 0 || limit > 100 || after_id.is_some_and(|n| n <= 0) {
            return Err(ListCommentsError::Invalid);
        }
        let rows = sqlx::query_as::<_, (i64, i64, String, bool, String, bool)>(concat!(
            r#"SELECT reply.id, b.id, b.title, (seen.reply_comment_id IS NOT NULL),
                      to_char(reply.created_at AT TIME ZONE 'UTC',
                              'YYYY-MM-DD"T"HH24:MI:SS.US"Z"'),
                      (mention.recipient_user_id IS NOT NULL)
               "#,
            visible_inbox!(),
            r#"
                 AND ($2::BIGINT IS NULL OR reply.id < $2)
                 AND ($3::BOOLEAN IS NULL OR (seen.reply_comment_id IS NOT NULL) = $3)
               ORDER BY reply.id DESC LIMIT $4"#
        ))
        .bind(actor_id)
        .bind(after_id)
        .bind(read)
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(|_| ListCommentsError::Unavailable)?;
        Ok(rows
            .into_iter()
            .map(
                |(comment_id, book_id, book_title, is_read, created_at, is_mention)| InboxEntry {
                    reply: ReceivedReply {
                        comment_id,
                        book_id,
                        book_title,
                        is_read,
                    },
                    created_at,
                    is_mention,
                },
            )
            .collect())
    }
}
