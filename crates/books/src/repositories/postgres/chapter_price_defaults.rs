//! B-owned preferences. Live session and owner guards precede every write.
//! No chapter version, sale flag, ledger, purchase or entitlement is modified.
use super::{book_guest_reading::lock_session, PgAuthoring};
use crate::services::{
    authoring::AuthorError,
    chapter_price_defaults::{validate_override, AuthorChapterPrice, BookChapterPrice},
};
use sqlx::{Postgres, Transaction};

pub(super) async fn lock_book_owner(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    book: i64,
) -> Result<(), AuthorError> {
    lock_owner_for_preferences(tx, actor, book, false).await
}

/// Pricing only: verified pending removal may still admit chapter purchases.
/// Never use this lock as authority for age, guest policy or chapter edits.
pub(super) async fn lock_book_price_owner(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    book: i64,
) -> Result<(), AuthorError> {
    lock_owner_for_preferences(tx, actor, book, true).await
}

async fn lock_owner_for_preferences(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    book: i64,
    price_only: bool,
) -> Result<(), AuthorError> {
    let locked: Option<i64> = sqlx::query_scalar(
        "SELECT b.id FROM books b WHERE b.id=$1 AND b.owner_user_id=$2
           AND NOT b.is_deleted AND NOT b.admin_hold
           AND b.visibility_status<>'blocked'
           AND (b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                OR ($3 AND (b.lifecycle_status='pending_deletion' AND b.visibility_status='active'
                    AND tor_book_direct_current_eligible(
                        b.id,b.visibility,b.lifecycle_status,b.lifecycle_revision,b.owner_user_id))))
         FOR UPDATE OF b",
    )
    .bind(book)
    .bind(actor)
    .bind(price_only)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    locked.ok_or(AuthorError::Missing)?;
    let member: Option<i64> = sqlx::query_scalar(
        "SELECT user_id FROM book_members WHERE book_id=$1 AND user_id=$2
           AND role='owner' AND is_active FOR SHARE",
    )
    .bind(book)
    .bind(actor)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    member.ok_or(AuthorError::Missing)?;
    Ok(())
}

impl PgAuthoring {
    pub async fn author_chapter_price_default(
        &self,
        actor: i64,
    ) -> Result<AuthorChapterPrice, AuthorError> {
        let (price_minor, revision): (i64, i64) = sqlx::query_as(
            "SELECT COALESCE(p.price_minor,0),COALESCE(p.revision,0)
             FROM users u LEFT JOIN author_chapter_price_defaults p ON p.user_id=u.id
             WHERE u.id=$1 AND u.account_state='active'",
        )
        .bind(actor)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Missing)?;
        Ok(AuthorChapterPrice {
            price_minor,
            revision,
        })
    }

    pub async fn owned_chapter_price_default(
        &self,
        actor: i64,
        book: i64,
    ) -> Result<Option<BookChapterPrice>, AuthorError> {
        let row: Option<(Option<i64>, i64, i64)> = sqlx::query_as(
            "SELECT b.chapter_price_override_minor,COALESCE(p.price_minor,0),
                    b.chapter_price_revision
             FROM books b
             JOIN users u ON u.id=b.owner_user_id AND u.account_state='active'
             JOIN book_members m ON m.book_id=b.id AND m.user_id=u.id
                AND m.role='owner' AND m.is_active
             LEFT JOIN author_chapter_price_defaults p ON p.user_id=u.id
             WHERE b.id=$1 AND b.owner_user_id=$2
               AND NOT b.is_deleted AND NOT b.admin_hold
               AND b.visibility_status<>'blocked'
               AND (b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                    OR (b.lifecycle_status='pending_deletion' AND b.visibility_status='active'
                    AND tor_book_direct_current_eligible(
                        b.id,b.visibility,b.lifecycle_status,b.lifecycle_revision,b.owner_user_id)))",
        )
        .bind(book)
        .bind(actor)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        Ok(row.map(
            |(override_minor, author_minor, revision)| BookChapterPrice {
                override_minor,
                author_minor,
                revision,
            },
        ))
    }

    pub async fn update_author_chapter_price_default(
        &self,
        actor: i64,
        digest: &[u8; 32],
        expected_revision: i64,
        price_minor: i64,
    ) -> Result<i64, AuthorError> {
        validate_override(Some(price_minor))?;
        if expected_revision < 0 {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        if lock_session(&mut tx, digest).await? != actor {
            return Err(AuthorError::Forbidden);
        }
        // Insert-if-absent serializes the first write without upgrading the
        // live account SHARE lock or changing the profile's own revision.
        sqlx::query(
            "INSERT INTO author_chapter_price_defaults(user_id) VALUES($1)
             ON CONFLICT(user_id) DO NOTHING",
        )
        .bind(actor)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let revision: i64 = sqlx::query_scalar(
            "UPDATE author_chapter_price_defaults
             SET price_minor=$3,revision=revision+1,updated_at=clock_timestamp()
             WHERE user_id=$1 AND revision=$2
             RETURNING revision",
        )
        .bind(actor)
        .bind(expected_revision)
        .bind(price_minor)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Conflict)?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(revision)
    }

    pub async fn update_owned_chapter_price_default(
        &self,
        actor: i64,
        digest: &[u8; 32],
        book: i64,
        expected_revision: i64,
        override_minor: Option<i64>,
    ) -> Result<i64, AuthorError> {
        validate_override(override_minor)?;
        if expected_revision < 0 {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        if lock_session(&mut tx, digest).await? != actor {
            return Err(AuthorError::Forbidden);
        }
        lock_book_price_owner(&mut tx, actor, book).await?;
        let revision: i64 = sqlx::query_scalar(
            "UPDATE books
             SET chapter_price_override_minor=$4,chapter_price_revision=chapter_price_revision+1
             WHERE id=$1 AND owner_user_id=$2 AND chapter_price_revision=$3
             RETURNING chapter_price_revision",
        )
        .bind(book)
        .bind(actor)
        .bind(expected_revision)
        .bind(override_minor)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Conflict)?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(revision)
    }
}
