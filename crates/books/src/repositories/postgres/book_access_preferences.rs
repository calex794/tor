//! One atomic owner save for the access and price pane (S020/AUTH-READ).
//! Existing age and guest-policy writers keep their original ACLs and audit.
use super::{
    book_access_level::upgrade_access_level_in_tx,
    book_guest_reading::{lock_session, replace_guest_reading_in_tx},
    chapter_price_defaults::{lock_book_owner, lock_book_price_owner},
    PgAuthoring,
};
use crate::services::{authoring::AuthorError, chapter_price_defaults::validate_override};
use tor_contracts::guest_reading::GuestReadingPolicy;

#[derive(Clone, Copy, Debug)]
pub struct BookAccessPreferences<'a> {
    pub age: Option<(&'a str, &'a str, bool)>,
    pub guest: Option<(i64, GuestReadingPolicy, bool)>,
    pub price: (i64, Option<i64>),
    pub discount: Option<(i64, Option<i16>)>,
}

impl PgAuthoring {
    pub async fn update_book_access_preferences(
        &self,
        actor: i64,
        digest: &[u8; 32],
        book: i64,
        input: BookAccessPreferences<'_>,
    ) -> Result<(), AuthorError> {
        validate_override(input.price.1)?;
        if input.price.0 < 0
            || input.discount.is_some_and(|(revision, value)| {
                revision < 0 || value.is_some_and(|v| !(0..=99).contains(&v))
            })
            || input
                .age
                .is_some_and(|(expected, requested, confirmed)| expected != requested && !confirmed)
        {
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
        if input.age.is_none() && input.guest.is_none() {
            lock_book_price_owner(&mut tx, actor, book).await?;
        } else {
            lock_book_owner(&mut tx, actor, book).await?;
        }
        // Guest, age and pricing all share the locked Book. A later error rolls
        // back the earlier policy update and its audit event as well.
        if let Some((revision, policy, admitted)) = input.guest {
            replace_guest_reading_in_tx(
                &mut tx,
                digest,
                actor,
                book,
                revision,
                policy,
                if admitted { None } else { Some(actor) },
            )
            .await?;
        }
        if let Some((expected, requested, _)) = input.age {
            upgrade_access_level_in_tx(&mut tx, actor, book, expected, requested).await?;
        }
        let current: (Option<i64>, i64, Option<i16>, i64) = sqlx::query_as(
            "SELECT chapter_price_override_minor,chapter_price_revision,
                    batch_discount_override_percent,batch_discount_revision
             FROM books WHERE id=$1",
        )
        .bind(book)
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if current.1 != input.price.0
            || input
                .discount
                .is_some_and(|(revision, _)| revision != current.3)
        {
            return Err(AuthorError::Conflict);
        }
        if current.0 != input.price.1 {
            let count = sqlx::query(
                "UPDATE books
                 SET chapter_price_override_minor=$4,chapter_price_revision=chapter_price_revision+1
                 WHERE id=$1 AND owner_user_id=$2 AND chapter_price_revision=$3",
            )
            .bind(book)
            .bind(actor)
            .bind(input.price.0)
            .bind(input.price.1)
            .execute(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?
            .rows_affected();
            if count != 1 {
                return Err(AuthorError::Conflict);
            }
        }
        if let Some((revision, percent)) = input.discount
            && current.2 != percent
        {
            let count = sqlx::query(
                "UPDATE books
                 SET batch_discount_override_percent=$4,batch_discount_revision=batch_discount_revision+1
                 WHERE id=$1 AND owner_user_id=$2 AND batch_discount_revision=$3",
            )
            .bind(book)
            .bind(actor)
            .bind(revision)
            .bind(percent)
            .execute(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?
            .rows_affected();
            if count != 1 {
                return Err(AuthorError::Conflict);
            }
        }
        tx.commit().await.map_err(|_| AuthorError::Unavailable)
    }
}
