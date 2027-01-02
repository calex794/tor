//! ENOT #1467: persist explicit account and book policy revisions, not an offer.
use super::{
    book_guest_reading::lock_session, chapter_price_defaults::lock_book_price_owner, PgAuthoring,
};
use crate::services::{authoring::AuthorError, chapter_price_defaults::validate_override};
use sqlx::{Postgres, Transaction};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AccountVolumeDiscount {
    pub percent: i16,
    pub revision: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BookVolumeDiscount {
    pub override_percent: Option<i16>,
    pub book_revision: i64,
    pub account: AccountVolumeDiscount,
}

impl BookVolumeDiscount {
    pub fn effective_percent(self) -> i16 {
        self.override_percent.unwrap_or(self.account.percent)
    }
}

fn validate(percent: Option<i16>, revision: i64) -> Result<(), AuthorError> {
    if revision < 0 || percent.is_some_and(|value| !(0..=99).contains(&value)) {
        return Err(AuthorError::Invalid);
    }
    Ok(())
}

async fn lock_account_volume_settings(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
) -> Result<(), AuthorError> {
    sqlx::query(
        "SELECT pg_advisory_xact_lock(
            hashtextextended('tor.s035.volume_policy:' || $1::bigint::text,0))",
    )
    .bind(actor)
    .execute(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    sqlx::query(
        "INSERT INTO author_chapter_price_defaults(user_id) VALUES($1)
         ON CONFLICT(user_id) DO NOTHING",
    )
    .bind(actor)
    .execute(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    Ok(())
}

impl PgAuthoring {
    pub async fn author_volume_discount(
        &self,
        actor: i64,
    ) -> Result<AccountVolumeDiscount, AuthorError> {
        let (percent, revision): (i16, i64) = sqlx::query_as(
            "SELECT COALESCE(p.batch_discount_percent,0::smallint),
                    COALESCE(p.batch_discount_revision,0)
             FROM users u LEFT JOIN author_chapter_price_defaults p ON p.user_id=u.id
             WHERE u.id=$1 AND u.account_state='active'",
        )
        .bind(actor)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Missing)?;
        Ok(AccountVolumeDiscount { percent, revision })
    }

    pub async fn owned_volume_discount(
        &self,
        actor: i64,
        book: i64,
    ) -> Result<Option<BookVolumeDiscount>, AuthorError> {
        let row: Option<(Option<i16>, i64, i16, i64)> = sqlx::query_as(
            "SELECT b.batch_discount_override_percent,b.batch_discount_revision,
                    COALESCE(p.batch_discount_percent,0::smallint),
                    COALESCE(p.batch_discount_revision,0)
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
            |(override_percent, book_revision, percent, revision)| BookVolumeDiscount {
                override_percent,
                book_revision,
                account: AccountVolumeDiscount { percent, revision },
            },
        ))
    }

    pub async fn update_author_volume_discount(
        &self,
        actor: i64,
        digest: &[u8; 32],
        expected_revision: i64,
        percent: i16,
    ) -> Result<i64, AuthorError> {
        validate(Some(percent), expected_revision)?;
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        if lock_session(&mut tx, digest).await? != actor {
            return Err(AuthorError::Forbidden);
        }
        lock_account_volume_settings(&mut tx, actor).await?;
        let revision: i64 = sqlx::query_scalar(
            "UPDATE author_chapter_price_defaults
             SET batch_discount_percent=$3,batch_discount_revision=batch_discount_revision+1,
                 updated_at=clock_timestamp()
             WHERE user_id=$1 AND batch_discount_revision=$2
             RETURNING batch_discount_revision",
        )
        .bind(actor)
        .bind(expected_revision)
        .bind(percent)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Conflict)?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(revision)
    }

    pub async fn update_owned_volume_discount(
        &self,
        actor: i64,
        digest: &[u8; 32],
        book: i64,
        expected_revision: i64,
        override_percent: Option<i16>,
    ) -> Result<i64, AuthorError> {
        validate(override_percent, expected_revision)?;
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
             SET batch_discount_override_percent=$4,
                 batch_discount_revision=batch_discount_revision+1
             WHERE id=$1 AND owner_user_id=$2 AND batch_discount_revision=$3
             RETURNING batch_discount_revision",
        )
        .bind(book)
        .bind(actor)
        .bind(expected_revision)
        .bind(override_percent)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Conflict)?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(revision)
    }

    /// Save both visible preferences in one transaction. One stale revision
    /// leaves the price suggestion and discount policy unchanged.
    pub async fn update_account_price_and_volume(
        &self,
        actor: i64,
        digest: &[u8; 32],
        revisions: (i64, i64),
        price_minor: i64,
        percent: i16,
    ) -> Result<(), AuthorError> {
        validate_override(Some(price_minor))?;
        validate(Some(percent), revisions.1)?;
        if revisions.0 < 0 {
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
        lock_account_volume_settings(&mut tx, actor).await?;
        let count = sqlx::query(
            "UPDATE author_chapter_price_defaults
             SET price_minor=$4,revision=revision+1,batch_discount_percent=$5,
                 batch_discount_revision=batch_discount_revision+1,updated_at=clock_timestamp()
             WHERE user_id=$1 AND revision=$2 AND batch_discount_revision=$3",
        )
        .bind(actor)
        .bind(revisions.0)
        .bind(revisions.1)
        .bind(price_minor)
        .bind(percent)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .rows_affected();
        if count != 1 {
            return Err(AuthorError::Conflict);
        }
        tx.commit().await.map_err(|_| AuthorError::Unavailable)
    }

    pub async fn update_book_price_and_volume(
        &self,
        actor: i64,
        digest: &[u8; 32],
        book: i64,
        revisions: (i64, i64),
        override_minor: Option<i64>,
        override_percent: Option<i16>,
    ) -> Result<(), AuthorError> {
        validate_override(override_minor)?;
        validate(override_percent, revisions.1)?;
        if revisions.0 < 0 {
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
        let count = sqlx::query(
            "UPDATE books
             SET chapter_price_override_minor=$5,chapter_price_revision=chapter_price_revision+1,
                 batch_discount_override_percent=$6,batch_discount_revision=batch_discount_revision+1
             WHERE id=$1 AND owner_user_id=$2 AND chapter_price_revision=$3
               AND batch_discount_revision=$4",
        )
        .bind(book)
        .bind(actor)
        .bind(revisions.0)
        .bind(revisions.1)
        .bind(override_minor)
        .bind(override_percent)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .rows_affected();
        if count != 1 {
            return Err(AuthorError::Conflict);
        }
        tx.commit().await.map_err(|_| AuthorError::Unavailable)
    }
}
