//! E-02 first database slice: public book comments only.
//! This repository never grants reading rights and never exposes chapter comments.
use crate::domain::mentions;
use sqlx::PgPool;
use std::collections::HashMap;

#[derive(Clone)]
pub struct PgPublicBookComments {
    pool: PgPool,
}

#[derive(Debug, Eq, PartialEq)]
pub enum CreateResult {
    Created(i64),
    Replayed(i64),
    Conflict,
    NotFound,
    Unavailable,
}

#[derive(Debug, Eq, PartialEq)]
pub struct PublicComment {
    pub id: i64,
    pub author_user_id: i64,
    pub body: String,
    pub parent_id: Option<i64>,
}

/// A private navigation reference, deliberately without either comment body.
#[derive(Debug, Eq, PartialEq)]
pub struct ReceivedReply {
    pub comment_id: i64,
    pub book_id: i64,
    pub book_title: String,
    pub is_read: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ListCommentsError {
    Invalid,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadStateResult {
    Updated,
    NotFound,
    Unavailable,
}

#[derive(Debug, Eq, PartialEq)]
pub struct MentionCandidate {
    pub user_id: i64,
    pub display_name: String,
}

impl PgPublicBookComments {
    /// Only active participants of this one visible book, never global user search.
    pub async fn mention_candidates(
        &self,
        actor_id: i64,
        book_id: i64,
        query: &str,
    ) -> Result<Vec<MentionCandidate>, ListCommentsError> {
        let q = query.trim();
        if actor_id <= 0
            || book_id <= 0
            || q.chars().count() < 2
            || q.chars().count() > 64
            || q.contains('%')
        {
            return Err(ListCommentsError::Invalid);
        }
        let rows = sqlx::query_as::<_, (i64, String)>(
            "SELECT u.id, u.display_name FROM users u
             LEFT JOIN account_settings s ON s.user_id=u.id
             JOIN discussion_comments c ON c.author_user_id=u.id
             JOIN books b ON b.id=c.book_id
             JOIN users actor ON actor.id=$2 AND actor.account_state='active'
             WHERE c.book_id=$1 AND c.visibility='visible'
               AND c.chapter_id IS NULL AND c.version_id IS NULL
               AND b.visibility='public' AND b.visibility_status='active'
               AND b.lifecycle_status<>'pending_deletion'
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND (b.access_level='basic'
                 OR (b.access_level='adult' AND actor.adult_enabled)
                 OR (b.access_level='pro_adult' AND EXISTS (
                   SELECT 1 FROM user_level_grants age
                   WHERE age.user_id=actor.id AND age.level='pro_adult' AND age.is_active))
                 OR EXISTS (
                   SELECT 1 FROM account_roles role
                   WHERE role.user_id=actor.id AND role.role='administrator' AND role.is_active))
               AND u.id<>$2
               AND (
                 left(lower(u.display_name),char_length($3::text))=lower($3)
                 OR left(s.handle,char_length($3::text))=lower($3)
               )
             GROUP BY u.id,u.display_name ORDER BY lower(u.display_name),u.id LIMIT 20",
        )
        .bind(book_id)
        .bind(actor_id)
        .bind(q)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| ListCommentsError::Unavailable)?;
        Ok(rows
            .into_iter()
            .map(|(user_id, display_name)| MentionCandidate {
                user_id,
                display_name,
            })
            .collect())
    }

    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Called only with a verified session actor. Never take actor from an HTTP body.
    /// Same transaction protects both the target visibility and idempotent mutation.
    pub async fn create(
        &self,
        actor_id: i64,
        book_id: i64,
        body: &str,
        command_key: &str,
        payload_hash: &[u8],
    ) -> CreateResult {
        self.create_with_parent(actor_id, book_id, body, command_key, payload_hash, None)
            .await
    }

    /// Same canonical comment and replay identity, with an optional reply target.
    pub async fn create_with_parent(
        &self,
        actor_id: i64,
        book_id: i64,
        body: &str,
        command_key: &str,
        payload_hash: &[u8],
        parent_id: Option<i64>,
    ) -> CreateResult {
        if actor_id <= 0
            || book_id <= 0
            || parent_id.is_some_and(|id| id <= 0)
            || body.is_empty()
            || body.trim() != body
            || body.chars().count() > 2000
            || body.contains('\0')
            || command_key.len() != 43
            || !command_key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            || payload_hash.len() != 32
        {
            return CreateResult::Conflict;
        }
        let mut tx = match self.pool.begin().await {
            Ok(tx) => tx,
            Err(_) => return CreateResult::Unavailable,
        };
        // Lock publication state: a parallel withdrawal cannot race past the
        // comment insert. Hidden/held/deleted objects never permit a new write.
        let allowed = sqlx::query_scalar::<_, i64>(
            "SELECT b.id FROM books b
             JOIN users u ON u.id=$2 AND u.account_state='active'
             WHERE b.id=$1 AND b.visibility='public' AND b.visibility_status='active'
               AND b.lifecycle_status<>'pending_deletion'
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND (b.access_level='basic'
                 OR (b.access_level='adult' AND u.adult_enabled)
                 OR (b.access_level='pro_adult' AND EXISTS (
                   SELECT 1 FROM user_level_grants age
                   WHERE age.user_id=u.id AND age.level='pro_adult' AND age.is_active
                   FOR SHARE OF age))
                 OR EXISTS (
                   SELECT 1 FROM account_roles role
                   WHERE role.user_id=u.id AND role.role='administrator' AND role.is_active
                   FOR SHARE OF role))
             FOR SHARE OF b,u",
        )
        .bind(book_id)
        .bind(actor_id)
        .fetch_optional(&mut *tx)
        .await;
        match allowed {
            Ok(Some(_)) => {}
            Ok(None) => return CreateResult::NotFound,
            Err(_) => return CreateResult::Unavailable,
        }
        // Lock the exact visible parent until commit. A concurrent moderation
        // update must serialize with this write; no copied parent body is stored.
        if let Some(parent_id) = parent_id {
            let parent = sqlx::query_scalar::<_, i64>(
                "SELECT id FROM discussion_comments
                 WHERE id=$1 AND book_id=$2 AND visibility='visible'
                   AND chapter_id IS NULL AND version_id IS NULL FOR SHARE",
            )
            .bind(parent_id)
            .bind(book_id)
            .fetch_optional(&mut *tx)
            .await;
            match parent {
                Ok(Some(_)) => {}
                Ok(None) => return CreateResult::NotFound,
                Err(_) => return CreateResult::Unavailable,
            }
        }
        // Resolve structured IDs solely against visible participants of this book.
        // This prevents arbitrary user-id tokens from creating notifications.
        let tokens = mentions::tokens(body);
        let mut handles: Vec<_> = tokens
            .iter()
            .filter_map(|token| match &token.key {
                mentions::MentionKey::Handle(handle) => Some(handle.as_str()),
                _ => None,
            })
            .collect();
        handles.sort_unstable();
        handles.dedup();
        // The 2,000-character body limit bounds this batch. The handle is
        // unique in account_settings; no account details are returned.
        let by_handle: HashMap<_, _> = if handles.is_empty() {
            HashMap::new()
        } else {
            match sqlx::query_as::<_, (String, i64)>(
                "SELECT handle,user_id FROM account_settings WHERE handle=ANY($1::text[])",
            )
            .bind(&handles)
            .fetch_all(&mut *tx)
            .await
            {
                Ok(rows) => rows.into_iter().collect(),
                Err(_) => return CreateResult::Unavailable,
            }
        };
        // Preserve token order: canonicalisation selects the first five
        // distinct eligible recipients, not the database's row order.
        let verified: Vec<_> = tokens
            .iter()
            .filter_map(|token| {
                let target = match &token.key {
                    mentions::MentionKey::User(id) => Some(*id),
                    mentions::MentionKey::Handle(handle) => by_handle.get(handle).copied(),
                    mentions::MentionKey::InvalidUserToken => None,
                };
                target.map(|id| (token.key.clone(), id))
            })
            .collect();
        let ids: Vec<i64> = verified.iter().map(|(_, id)| *id).collect();
        let eligible = if ids.is_empty() {
            Vec::new()
        } else {
            match sqlx::query_scalar::<_, i64>(
                "SELECT DISTINCT c.author_user_id FROM discussion_comments c
                 JOIN users u ON u.id=c.author_user_id
                 WHERE c.book_id=$1 AND c.visibility='visible'
                   AND c.chapter_id IS NULL AND c.version_id IS NULL
                   AND c.author_user_id=ANY($2) AND c.author_user_id<>$3
                 ORDER BY c.author_user_id",
            )
            .bind(book_id)
            .bind(&ids)
            .bind(actor_id)
            .fetch_all(&mut *tx)
            .await
            {
                Ok(ids) => ids,
                Err(_) => return CreateResult::Unavailable,
            }
        };
        let verified = verified
            .into_iter()
            .filter(|(_, id)| eligible.contains(id))
            .collect::<Vec<_>>();
        let resolved = mentions::canonicalize(body, &verified, actor_id);
        let clean_body = resolved.canonical_body;
        if clean_body.chars().count() > 2000 {
            return CreateResult::Conflict;
        }
        let eligible = resolved.recipients;
        // Serialize attempts with the same actor/key on the same PostgreSQL row.
        // A conflicting key must not silently return a different saved comment.
        let inserted = sqlx::query_scalar::<_, i64>(
            "INSERT INTO discussion_comments
               (author_user_id,book_id,body,command_key,command_hash,visibility,parent_id,submitted_body_sha256)
             VALUES ($1,$2,$3,$4,$5,'visible',$6,sha256(convert_to($7,'UTF8')))
             ON CONFLICT (author_user_id,command_key) DO NOTHING
             RETURNING id",
        )
        .bind(actor_id)
        .bind(book_id)
        .bind(&clean_body)
        .bind(command_key)
        .bind(payload_hash)
        .bind(parent_id)
        .bind(body)
        .fetch_optional(&mut *tx)
        .await;
        let result = match inserted {
            Ok(Some(id)) => CreateResult::Created(id),
            Ok(None) => {
                let original = sqlx::query_as::<_, (i64, i64, Vec<u8>, String, Option<i64>, bool)>(
                    "SELECT id,book_id,command_hash,body,parent_id,
                       COALESCE(submitted_body_sha256=sha256(convert_to($3,'UTF8')),false) AS same_submission
                     FROM discussion_comments
                     WHERE author_user_id=$1 AND command_key=$2 AND book_id IS NOT NULL",
                )
                .bind(actor_id)
                .bind(command_key)
                .bind(body)
                .fetch_optional(&mut *tx)
                .await;
                match original {
                    Ok(Some((id, original_book, hash, old_body, old_parent, same_submission)))
                        if original_book == book_id
                            && hash == payload_hash
                            && old_parent == parent_id
                            && (same_submission || old_body == clean_body) =>
                    {
                        CreateResult::Replayed(id)
                    }
                    Ok(_) => CreateResult::Conflict,
                    Err(_) => CreateResult::Unavailable,
                }
            }
            Err(_) => CreateResult::Unavailable,
        };
        // A replay may occur after moderation changed who is mentionable.
        // Preserve the original notification set; never add new recipients.
        if let CreateResult::Created(id) = result {
            if !eligible.is_empty()
                && sqlx::query(
                    "INSERT INTO discussion_comment_mentions(comment_id,recipient_user_id)
                     SELECT $1,recipient FROM unnest($2::bigint[]) AS recipients(recipient)
                     ON CONFLICT DO NOTHING",
                )
                .bind(id)
                .bind(&eligible)
                .execute(&mut *tx)
                .await
                .is_err()
            {
                return CreateResult::Unavailable;
            }
        }
        if matches!(result, CreateResult::Created(_) | CreateResult::Replayed(_))
            && tx.commit().await.is_err()
        {
            return CreateResult::Unavailable;
        }
        result
    }

    /// A pending_deletion Book can retain a private reply reference for a
    /// still-eligible reader; only public discovery excludes its metadata.
    /// Derive recipients from canonical parents, never from browser input or
    /// copied notification text. Recheck both comments and the book in one query.
    pub async fn received_replies(
        &self,
        actor_id: i64,
        limit: u16,
    ) -> Result<Vec<ReceivedReply>, ListCommentsError> {
        if actor_id <= 0 || limit == 0 || limit > 100 {
            return Err(ListCommentsError::Invalid);
        }
        let rows = sqlx::query_as::<_, (i64, i64, String, bool)>(
            "SELECT reply.id, b.id, b.title, (seen.reply_comment_id IS NOT NULL)
             FROM discussion_comments reply
             JOIN discussion_comments parent ON parent.id=reply.parent_id
             JOIN books b ON b.id=reply.book_id
             JOIN users u ON u.id=$1 AND u.account_state='active'
             LEFT JOIN discussion_reply_reads seen
               ON seen.recipient_user_id=$1 AND seen.reply_comment_id=reply.id
             WHERE parent.author_user_id=$1 AND reply.author_user_id<>$1
               AND parent.book_id=reply.book_id
               AND parent.chapter_id IS NULL AND reply.chapter_id IS NULL
               AND parent.version_id IS NULL AND reply.version_id IS NULL
               AND parent.visibility='visible' AND reply.visibility='visible'
               AND b.visibility='public' AND b.visibility_status='active' AND NOT b.admin_hold AND NOT b.is_deleted
               AND (b.access_level='basic'
                    OR (b.access_level='adult' AND u.adult_enabled)
                    OR (b.access_level='pro_adult' AND EXISTS (
                        SELECT 1 FROM user_level_grants age
                        WHERE age.user_id=u.id AND age.level='pro_adult' AND age.is_active))
                    OR EXISTS (
                        SELECT 1 FROM account_roles role
                        WHERE role.user_id=u.id AND role.role='administrator' AND role.is_active))
             ORDER BY reply.id DESC LIMIT $2",
        )
        .bind(actor_id)
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(|_| ListCommentsError::Unavailable)?;
        Ok(rows
            .into_iter()
            .map(|(comment_id, book_id, book_title, is_read)| ReceivedReply {
                comment_id,
                book_id,
                book_title,
                is_read,
            })
            .collect())
    }

    /// Update a single received reply, never an arbitrary comment or a client-supplied recipient.
    /// The parent, reply, and public book remain visible and locked until commit.
    pub async fn set_reply_read_state(
        &self,
        actor_id: i64,
        reply_id: i64,
        read: bool,
    ) -> ReadStateResult {
        if actor_id <= 0 || reply_id <= 0 {
            return ReadStateResult::NotFound;
        }
        let mut tx = match self.pool.begin().await {
            Ok(tx) => tx,
            Err(_) => return ReadStateResult::Unavailable,
        };
        let allowed = sqlx::query_scalar::<_, i64>(
            "SELECT reply.id
             FROM discussion_comments reply
             LEFT JOIN discussion_comments parent ON parent.id=reply.parent_id
             LEFT JOIN discussion_comment_mentions mention
               ON mention.comment_id=reply.id AND mention.recipient_user_id=$1
             JOIN books b ON b.id=reply.book_id
             JOIN users u ON u.id=$1 AND u.account_state='active'
             WHERE reply.id=$2
               AND (parent.author_user_id=$1 OR mention.recipient_user_id IS NOT NULL)
               AND reply.author_user_id<>$1
               AND (parent.id IS NULL OR (parent.book_id=reply.book_id
                 AND parent.chapter_id IS NULL AND parent.version_id IS NULL
                 AND parent.visibility='visible'))
               AND reply.chapter_id IS NULL AND reply.version_id IS NULL
               AND reply.visibility='visible'
               AND b.visibility='public' AND b.visibility_status='active' AND NOT b.admin_hold AND NOT b.is_deleted
               AND (b.access_level='basic'
                    OR (b.access_level='adult' AND u.adult_enabled)
                    OR (b.access_level='pro_adult' AND EXISTS (
                        SELECT 1 FROM user_level_grants age
                        WHERE age.user_id=u.id AND age.level='pro_adult' AND age.is_active
                        FOR SHARE OF age))
                    OR EXISTS (
                        SELECT 1 FROM account_roles role
                        WHERE role.user_id=u.id AND role.role='administrator' AND role.is_active
                        FOR SHARE OF role))
             FOR SHARE OF reply, b, u",
        )
        .bind(actor_id)
        .bind(reply_id)
        .fetch_optional(&mut *tx)
        .await;
        match allowed {
            Ok(Some(_)) => {}
            Ok(None) => return ReadStateResult::NotFound,
            Err(_) => return ReadStateResult::Unavailable,
        }
        let changed = if read {
            sqlx::query(
                "INSERT INTO discussion_reply_reads(recipient_user_id,reply_comment_id)
                 VALUES($1,$2) ON CONFLICT (recipient_user_id,reply_comment_id) DO NOTHING",
            )
            .bind(actor_id)
            .bind(reply_id)
            .execute(&mut *tx)
            .await
        } else {
            sqlx::query(
                "DELETE FROM discussion_reply_reads
                 WHERE recipient_user_id=$1 AND reply_comment_id=$2",
            )
            .bind(actor_id)
            .bind(reply_id)
            .execute(&mut *tx)
            .await
        };
        if changed.is_err() || tx.commit().await.is_err() {
            return ReadStateResult::Unavailable;
        }
        ReadStateResult::Updated
    }

    /// Only public/visible book comments; all rights are rechecked on every GET.
    /// Public callers are anonymous: only basic Book comments are indexable.
    /// Signed-in Book pages use list_for_session with server-derived digest.
    pub async fn list(
        &self,
        book_id: i64,
        after_id: Option<i64>,
        limit: u16,
    ) -> Result<Option<Vec<PublicComment>>, ListCommentsError> {
        self.list_for_session(book_id, after_id, limit, None)
            .await
            .map(|result| result.map(|(_, comments)| comments))
    }

    /// Resolve the Book title and its visible comments in ONE actor-scoped SQL
    /// statement. A revoked session/grant cannot leak reply bodies between
    /// a separate Book preflight and the actual comment fetch.
    pub async fn list_for_session(
        &self,
        book_id: i64,
        after_id: Option<i64>,
        limit: u16,
        session_digest: Option<&[u8; 32]>,
    ) -> Result<Option<(String, Vec<PublicComment>)>, ListCommentsError> {
        if book_id <= 0 || limit == 0 || limit > 100 || after_id.is_some_and(|n| n <= 0) {
            return Err(ListCommentsError::Invalid);
        }
        let rows = sqlx::query_as::<_, (String, Option<i64>, Option<i64>, Option<String>, Option<i64>)>(
            "SELECT b.title,c.id,c.author_user_id,c.body,c.parent_id
             FROM books b
             LEFT JOIN LATERAL (
                SELECT c.id,c.author_user_id,c.body,c.parent_id
                FROM discussion_comments c
                WHERE c.book_id=b.id AND c.visibility='visible'
                  AND c.chapter_id IS NULL AND c.version_id IS NULL
                  AND ($2::BIGINT IS NULL OR c.id<$2)
                ORDER BY c.id DESC LIMIT $3
             ) c ON TRUE
             WHERE b.id=$1 AND b.visibility='public' AND b.visibility_status='active'
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND ((b.access_level='basic' AND b.lifecycle_status<>'pending_deletion')
                 OR EXISTS (
                    SELECT 1 FROM sessions sess
                    JOIN users u ON u.id=sess.user_id AND u.account_state='active'
                    WHERE sess.token_hash=$4::bytea AND sess.revoked_at IS NULL
                      AND sess.expires_at>now()
                      AND (
                        b.access_level='basic'
                        OR (b.access_level='adult' AND u.adult_enabled)
                        OR (b.access_level='pro_adult' AND EXISTS (
                            SELECT 1 FROM user_level_grants age
                            WHERE age.user_id=u.id AND age.level='pro_adult' AND age.is_active))
                        OR EXISTS (
                            SELECT 1 FROM account_roles role
                            WHERE role.user_id=u.id AND role.role='administrator' AND role.is_active)
                      )
                 ))
             ORDER BY c.id DESC NULLS LAST",
        )
        .bind(book_id)
        .bind(after_id)
        .bind(i64::from(limit))
        .bind(session_digest.map(|digest| digest.as_slice()))
        .fetch_all(&self.pool)
        .await
        .map_err(|_| ListCommentsError::Unavailable)?;
        let Some((title, _, _, _, _)) = rows.first() else {
            return Ok(None);
        };
        let title = title.clone();
        let mut comments = Vec::new();
        for (_, id, author_user_id, body, parent_id) in rows {
            if let Some(id) = id {
                comments.push(PublicComment {
                    id,
                    author_user_id: author_user_id.ok_or(ListCommentsError::Unavailable)?,
                    body: body.ok_or(ListCommentsError::Unavailable)?,
                    parent_id,
                });
            }
        }
        Ok(Some((title, comments)))
    }
}
