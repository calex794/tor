//! S030. Invitations bind the real owner, recipient, and ownership epoch.
//! Both grant paths serialize with transfers and Layer edits on the Book.
use super::{AuthorError, PgBookMembers, Postgres, Transaction};

fn unavailable(_: sqlx::Error) -> AuthorError {
    AuthorError::Unavailable
}

impl PgBookMembers {
    /// An exact display name or numeric account ID only. No email lookup.
    pub async fn translator_candidates(
        &self,
        owner: i64,
        book: i64,
        query: &str,
    ) -> Result<Vec<(i64, String)>, AuthorError> {
        let term = query.trim();
        if term.is_empty() || term.chars().count() > 80 || term.contains('@') {
            return Ok(Vec::new());
        }
        let id = term.parse::<i64>().ok().filter(|n| *n > 0);
        sqlx::query_as(
            "SELECT u.id,u.display_name FROM users u
             JOIN books b ON b.id=$1 AND b.owner_user_id=$2
             JOIN book_members m ON m.book_id=b.id AND m.user_id=$2
               AND m.is_active AND m.role='owner'
             WHERE (u.id=$3 OR u.display_name=$4) AND u.id<>$2
               AND u.account_state='active' AND strpos(u.display_name,'@')=0
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND b.visibility_status<>'blocked'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND NOT EXISTS (SELECT 1 FROM book_members x
                               WHERE x.book_id=b.id AND x.user_id=u.id AND x.is_active)
               AND NOT EXISTS (SELECT 1 FROM social_user_blocks x
                               WHERE (x.blocker_id=$2 AND x.blocked_id=u.id)
                                  OR (x.blocker_id=u.id AND x.blocked_id=$2))
               AND NOT EXISTS (SELECT 1 FROM book_translator_invitations x
                               WHERE x.book_id=b.id AND x.recipient_id=u.id AND x.decision IS NULL)
             ORDER BY (u.id=$3) DESC,u.id LIMIT 10",
        )
        .bind(book)
        .bind(owner)
        .bind(id)
        .bind(term)
        .fetch_all(&self.pool)
        .await
        .map_err(unavailable)
    }

    async fn invitation_guard(
        tx: &mut Transaction<'_, Postgres>,
        owner: i64,
        book: i64,
        recipient: i64,
        epoch: i64,
    ) -> Result<(), AuthorError> {
        if owner == recipient || owner <= 0 || recipient <= 0 || book <= 0 || epoch <= 0 {
            return Err(AuthorError::Invalid);
        }
        let users: Vec<(i64, bool)> = sqlx::query_as(
            "SELECT id,adult_enabled FROM users WHERE id IN ($1,$2)
             AND account_state='active' ORDER BY id FOR SHARE",
        )
        .bind(owner)
        .bind(recipient)
        .fetch_all(&mut **tx)
        .await
        .map_err(unavailable)?;
        if users.len() != 2 {
            return Err(AuthorError::Missing);
        }
        Self::require_owner(tx, owner, book).await?;
        let pro: Option<i64> = sqlx::query_scalar(
            "SELECT user_id FROM user_level_grants
             WHERE user_id=$1 AND level='pro_adult' AND is_active FOR SHARE",
        )
        .bind(recipient)
        .fetch_optional(&mut **tx)
        .await
        .map_err(unavailable)?;
        let adult = users.contains(&(recipient, true)) || pro.is_some();
        let eligible: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM books b WHERE b.id=$1
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND (b.access_level='basic' OR (b.access_level='adult' AND $5)
                    OR (b.access_level='pro_adult' AND $6))
               AND COALESCE((SELECT MAX(id)+1 FROM book_owner_transfer_events
                             WHERE book_id=b.id),1)=$4
               AND NOT EXISTS(SELECT 1 FROM book_members m WHERE m.book_id=b.id
                              AND m.user_id=$3 AND m.is_active)
               AND NOT EXISTS(SELECT 1 FROM commerce_layer_version_books WHERE book_id=b.id)
               AND NOT EXISTS(SELECT 1 FROM social_user_blocks x
                              WHERE (x.blocker_id=$2 AND x.blocked_id=$3)
                                 OR (x.blocker_id=$3 AND x.blocked_id=$2)))",
        )
        .bind(book)
        .bind(owner)
        .bind(recipient)
        .bind(epoch)
        .bind(adult)
        .bind(pro.is_some())
        .fetch_one(&mut **tx)
        .await
        .map_err(unavailable)?;
        if !eligible {
            return Err(AuthorError::Conflict);
        }
        Ok(())
    }

    pub async fn invite_translator(
        &self,
        owner: i64,
        book: i64,
        recipient: i64,
        epoch: i64,
    ) -> Result<(), AuthorError> {
        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        Self::invitation_guard(&mut tx, owner, book, recipient, epoch).await?;
        let id: Option<i64> = sqlx::query_scalar(
            "INSERT INTO book_translator_invitations(book_id,owner_id,recipient_id,ownership_revision)
             SELECT $1,$2,$3,$4 WHERE NOT EXISTS (
                 SELECT 1 FROM book_translator_invitations
                 WHERE book_id=$1 AND recipient_id=$3 AND decision='declined'
                   AND created_at>clock_timestamp()-interval '1 day')
             ON CONFLICT DO NOTHING RETURNING id",
        )
        .bind(book)
        .bind(owner)
        .bind(recipient)
        .bind(epoch)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        let id = id.ok_or(AuthorError::Conflict)?;
        sqlx::query(
            "INSERT INTO outbox_events
               (event_type,schema_version,aggregate_kind,aggregate_id,dedupe_key,payload,required_consumers)
             VALUES('book.translator.invited',1,'book_invitation',$1,
                    'book-invite:' || $1::bigint,
                    jsonb_build_object('actor_user_id',$2::bigint,'recipient_user_id',$3::bigint,
                                       'object_id',$1::bigint),
                    ARRAY['user_notifications']::text[])",
        )
        .bind(id)
        .bind(owner)
        .bind(recipient)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)
    }

    pub async fn translator_inbox(
        &self,
        recipient: i64,
    ) -> Result<Vec<(i64, i64, i64)>, AuthorError> {
        sqlx::query_as(
            "SELECT i.id,i.book_id,i.owner_id FROM book_translator_invitations i
             JOIN books b ON b.id=i.book_id AND b.owner_user_id=i.owner_id
             JOIN users u ON u.id=i.owner_id AND u.account_state='active'
             WHERE i.recipient_id=$1 AND i.decision IS NULL AND NOT b.admin_hold AND NOT b.is_deleted
               AND b.visibility_status<>'blocked'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND NOT EXISTS (SELECT 1 FROM social_user_blocks x
                               WHERE (x.blocker_id=$1 AND x.blocked_id=i.owner_id)
                                  OR (x.blocker_id=i.owner_id AND x.blocked_id=$1))
             ORDER BY i.id DESC LIMIT 50",
        )
        .bind(recipient)
        .fetch_all(&self.pool)
        .await
        .map_err(unavailable)
    }

    pub async fn decide_translator(
        &self,
        recipient: i64,
        book: i64,
        invitation: i64,
        accept: bool,
    ) -> Result<(), AuthorError> {
        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        // Read first, then lock the Book before the invitation (same order as transfer).
        let (owner, epoch): (i64, i64) = sqlx::query_as(
            "SELECT owner_id,ownership_revision FROM book_translator_invitations
             WHERE id=$1 AND recipient_id=$2 AND book_id=$3 AND decision IS NULL",
        )
        .bind(invitation)
        .bind(recipient)
        .bind(book)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?
        .ok_or(AuthorError::Missing)?;
        if accept {
            Self::invitation_guard(&mut tx, owner, book, recipient, epoch).await?;
        }
        let result = sqlx::query(
            "UPDATE book_translator_invitations SET decision=$4
             WHERE id=$1 AND recipient_id=$2 AND book_id=$3 AND decision IS NULL",
        )
        .bind(invitation)
        .bind(recipient)
        .bind(book)
        .bind(if accept { "accepted" } else { "declined" })
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
        if result.rows_affected() != 1 {
            return Err(AuthorError::Conflict);
        }
        if accept {
            Self::insert_member(&mut tx, book, recipient, "translator").await?;
        }
        tx.commit().await.map_err(unavailable)
    }
}

impl PgBookMembers {
    pub async fn pending_translators(
        &self,
        owner: i64,
        book: i64,
    ) -> Result<Vec<(i64, i64)>, AuthorError> {
        sqlx::query_as(
            "SELECT i.id,i.recipient_id FROM book_translator_invitations i
             JOIN books b ON b.id=i.book_id AND b.owner_user_id=i.owner_id
             WHERE i.owner_id=$1 AND i.book_id=$2 AND i.decision IS NULL
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND b.visibility_status<>'blocked'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
             ORDER BY i.id DESC LIMIT 50",
        )
        .bind(owner)
        .bind(book)
        .fetch_all(&self.pool)
        .await
        .map_err(unavailable)
    }

    pub async fn cancel_translator(
        &self,
        owner: i64,
        book: i64,
        invitation: i64,
    ) -> Result<(), AuthorError> {
        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        Self::require_owner(&mut tx, owner, book).await?;
        let changed = sqlx::query(
            "UPDATE book_translator_invitations SET decision='cancelled'
             WHERE id=$1 AND owner_id=$2 AND book_id=$3 AND decision IS NULL",
        )
        .bind(invitation)
        .bind(owner)
        .bind(book)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
        if changed.rows_affected() != 1 {
            return Err(AuthorError::Missing);
        }
        tx.commit().await.map_err(unavailable)
    }
}
