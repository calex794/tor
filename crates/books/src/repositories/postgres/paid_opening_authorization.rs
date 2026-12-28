//! Materialize a stable clock anchor and revision, not execution permission.
use super::PgAuthoring;
use crate::services::{
    authoring::AuthorError,
    paid_opening_selection::{EffectivePaidOpening, PaidOpeningAuthorityStamp},
};
use sqlx::{Postgres, Transaction};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PaidOpeningAuthorization {
    pub id: i64,
    pub stamp: PaidOpeningAuthorityStamp,
    /// Moscow calendar days since 1970-01-01. Same exact policy never reanchors.
    pub anchor_day: i32,
}

impl PgAuthoring {
    pub async fn prepare_paid_opening_authorization(
        tx: &mut Transaction<'_, Postgres>,
        expected: EffectivePaidOpening,
    ) -> Result<PaidOpeningAuthorization, AuthorError> {
        Self::prepare_paid_opening_authorization_inner(tx, expected, None).await
    }

    /// Deterministic isolated PG witness. Runtime uses the database clock.
    #[doc(hidden)]
    pub async fn prepare_paid_opening_authorization_at(
        tx: &mut Transaction<'_, Postgres>,
        expected: EffectivePaidOpening,
        now_utc: i64,
    ) -> Result<PaidOpeningAuthorization, AuthorError> {
        if !(0..=253_402_300_799).contains(&now_utc) {
            return Err(AuthorError::Invalid);
        }
        Self::prepare_paid_opening_authorization_inner(tx, expected, Some(now_utc)).await
    }

    async fn prepare_paid_opening_authorization_inner(
        tx: &mut Transaction<'_, Postgres>,
        expected: EffectivePaidOpening,
        now_utc: Option<i64>,
    ) -> Result<PaidOpeningAuthorization, AuthorError> {
        let (stamp, config) = expected.execution_source().ok_or(AuthorError::Conflict)?;
        Self::lock_current_paid_opening_settings(tx, stamp.book_id, stamp.owner_id, expected)
            .await?;
        // Never consult a new wall-clock anchor for an already materialized
        // revision. Invalidated or superseded settings failed the lock above.
        let existing: Option<(i64, i32)> = sqlx::query_as(
            "SELECT id,anchor_day FROM book_paid_opening_authorizations
             WHERE book_id=$1 AND owner_user_id=$2 AND ownership_revision=$3
               AND selection_revision=$4 AND account_revision IS NOT DISTINCT FROM $5",
        )
        .bind(stamp.book_id)
        .bind(stamp.owner_id)
        .bind(stamp.ownership_revision)
        .bind(stamp.selection_revision)
        .bind(stamp.account_revision)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if let Some((id, anchor_day)) = existing {
            return Ok(PaidOpeningAuthorization {
                id,
                stamp,
                anchor_day,
            });
        }
        // First eligible Moscow day is today unless that day's minute already
        // passed; from that day onward repeat every M local calendar days.
        let (id, anchor_day): (i64, i32) = sqlx::query_as(
            "WITH local AS (
                 SELECT COALESCE(to_timestamp($6::bigint::double precision), clock_timestamp())
                        AT TIME ZONE 'Europe/Moscow' AS instant
             )
             INSERT INTO book_paid_opening_authorizations
               (book_id,owner_user_id,ownership_revision,selection_revision,account_revision,anchor_day)
             SELECT $1,$2,$3,$4,$5,instant::date-date '1970-01-01'
                    + CASE WHEN instant>date_trunc('day',instant)
                                + make_interval(mins=>$7::integer) THEN 1 ELSE 0 END
             FROM local RETURNING id,anchor_day",
        )
        .bind(stamp.book_id)
        .bind(stamp.owner_id)
        .bind(stamp.ownership_revision)
        .bind(stamp.selection_revision)
        .bind(stamp.account_revision)
        .bind(now_utc)
        .bind(config.policy.scheduled_minute())
        .fetch_one(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        Ok(PaidOpeningAuthorization {
            id,
            stamp,
            anchor_day,
        })
    }
}
