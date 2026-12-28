//! Materialize a dormant execution cap, not a due slot or a publication.
use super::{
    paid_opening_settings::{lock_owned_book, resolve_locked_selection},
    PaidOpeningAuthorization, PgAuthoring,
};
use crate::services::{
    authoring::AuthorError,
    paid_free_opening::OpeningCap,
    paid_opening_selection::{EffectivePaidOpening, PaidOpeningAuthorityStamp},
};
use sqlx::{Postgres, Transaction};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PreparedPaidOpeningExecution {
    pub authorization: PaidOpeningAuthorization,
    pub remaining: i32,
}

impl PgAuthoring {
    /// Called only by trusted orchestration. Book and (for Inherit) account
    /// settings remain locked until the transaction commits. No cap refill on
    /// replay, a new policy revision, or a switch from finite to unlimited.
    pub async fn prepare_paid_opening_execution(
        tx: &mut Transaction<'_, Postgres>,
        expected: EffectivePaidOpening,
    ) -> Result<PreparedPaidOpeningExecution, AuthorError> {
        let (_, config) = expected.execution_source().ok_or(AuthorError::Conflict)?;
        let auth = Self::prepare_paid_opening_authorization(tx, expected).await?;
        let configured = match config.configured_cap {
            OpeningCap::Unlimited => -1,
            OpeningCap::Remaining(value) => {
                i32::try_from(value).map_err(|_| AuthorError::Invalid)?
            }
        };
        let book = auth.stamp.book_id;
        // Book ownership serializes all writers. Do not adopt a synthetic or
        // otherwise unbound executable cap when entering the real path.
        let prior: Option<(Option<i64>, bool, i32)> = sqlx::query_as(
            "SELECT authorization_id,enabled,remaining_openings
             FROM book_paid_opening_execution_caps WHERE book_id=$1",
        )
        .bind(book)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let remaining = match prior {
            Some((None, _, _)) => return Err(AuthorError::Conflict),
            Some((Some(id), enabled, amount)) if id == auth.id => {
                if !enabled && amount != 0 {
                    return Err(AuthorError::Conflict);
                }
                return Ok(PreparedPaidOpeningExecution {
                    authorization: auth,
                    remaining: amount,
                });
            }
            Some((Some(_), _, amount)) if amount >= 0 && configured >= 0 => amount.min(configured),
            Some((Some(_), _, amount)) if amount >= 0 => amount,
            _ => configured,
        };
        // Same as ordinary owner transfer: Book -> Slot -> Cap. Never touch
        // a completed occurrence or revive a target belonging to an old one.
        sqlx::query(
            "UPDATE book_paid_free_opening_slots SET policy_invalidated_at=clock_timestamp()
             WHERE book_id=$1 AND policy_revision<>$2
               AND closed_at IS NULL AND policy_invalidated_at IS NULL",
        )
        .bind(book)
        .bind(auth.id)
        .execute(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        sqlx::query(
            "INSERT INTO book_paid_opening_execution_caps
                 (book_id,policy_revision,authorization_id,enabled,remaining_openings)
             VALUES($1,$2,$2,$3,$4)
             ON CONFLICT(book_id) DO UPDATE SET policy_revision=EXCLUDED.policy_revision,
                authorization_id=EXCLUDED.authorization_id,enabled=EXCLUDED.enabled,
                remaining_openings=EXCLUDED.remaining_openings",
        )
        .bind(book)
        .bind(auth.id)
        .bind(remaining != 0)
        .bind(remaining)
        .execute(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        Ok(PreparedPaidOpeningExecution {
            authorization: auth,
            remaining,
        })
    }

    /// Finalization fence, called in the same post-I/O transaction as the
    /// pointer, receipt and debit. Inherited edits serialize on their account
    /// row. Owner or book policy edits serialize on the already-held Book.
    pub(crate) async fn require_live_paid_opening_authorization(
        tx: &mut Transaction<'_, Postgres>,
        book: i64,
        id: i64,
    ) -> Result<(), AuthorError> {
        let (owner, ownership, selection, account): (i64, i64, i64, Option<i64>) = sqlx::query_as(
            "SELECT owner_user_id,ownership_revision,selection_revision,account_revision
             FROM book_paid_opening_authorizations WHERE book_id=$1 AND id=$2 FOR SHARE",
        )
        .bind(book)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Conflict)?;
        let actual_ownership = lock_owned_book(tx, book, owner).await?;
        let active: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM users WHERE id=$1 AND account_state='active' FOR SHARE",
        )
        .bind(owner)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if actual_ownership != ownership || active.is_none() {
            return Err(AuthorError::Conflict);
        }
        let (live, _) = resolve_locked_selection(tx, book, owner, ownership)
            .await?
            .and_then(EffectivePaidOpening::execution_source)
            .ok_or(AuthorError::Conflict)?;
        if live
            != (PaidOpeningAuthorityStamp {
                book_id: book,
                owner_id: owner,
                ownership_revision: ownership,
                selection_revision: selection,
                account_revision: account,
            })
        {
            return Err(AuthorError::Conflict);
        }
        Ok(())
    }
}
