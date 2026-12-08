//! Read-only bridge from UTC to #1467 Moscow calendar policy.
use super::PgAuthoring;
use crate::services::{
    authoring::AuthorError,
    paid_free_opening::{MoscowOpeningMinute, OpeningCap, PaidOpeningPolicy},
};

use sqlx::PgConnection;

const LAST_UNIX_SECOND: i64 = 253_402_300_799;
const LAST_ORDINAL_DAY: i32 = 2_932_896;

impl PgAuthoring {
    /// Resolve a candidate in UTC by passing through PostgreSQL's configured
    /// timezone database. The anchor is a Moscow calendar date expressed as
    /// days from 1970-01-01. No slots are inserted or claimed here.
    pub async fn plan_paid_free_opening_at(
        &self,
        policy: PaidOpeningPolicy,
        anchor_day: i32,
        not_before_utc: i64,
        cap: OpeningCap,
    ) -> Result<Option<i64>, AuthorError> {
        if !(0..=LAST_UNIX_SECOND).contains(&not_before_utc)
            || !(0..=LAST_ORDINAL_DAY).contains(&anchor_day)
        {
            return Err(AuthorError::Invalid);
        }
        if policy.new_opening_budget(0, cap) == 0 {
            return Ok(None);
        }
        let mut connection = self
            .pool
            .acquire()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let opening = Self::plan_paid_free_opening_on(
            &mut connection,
            policy,
            anchor_day,
            not_before_utc,
            cap,
        )
        .await;
        drop(connection);
        opening
    }

    pub(super) async fn plan_paid_free_opening_on(
        connection: &mut PgConnection,
        policy: PaidOpeningPolicy,
        anchor_day: i32,
        not_before_utc: i64,
        cap: OpeningCap,
    ) -> Result<Option<i64>, AuthorError> {
        if !(0..=LAST_UNIX_SECOND).contains(&not_before_utc)
            || !(0..=LAST_ORDINAL_DAY).contains(&anchor_day)
        {
            return Err(AuthorError::Invalid);
        }
        if policy.new_opening_budget(0, cap) == 0 {
            return Ok(None);
        }
        // At :00 the current minute is eligible. At :01–:59 planning must
        // move forward even when rounding crosses local midnight.
        let (day, minute): (i32, i32) = sqlx::query_as(
            "WITH local AS (
                 SELECT to_timestamp($1::double precision) AT TIME ZONE 'Europe/Moscow' AS t
             ), rounded AS (
                 SELECT date_trunc('minute',t)
                     + CASE WHEN extract(second FROM t)>0 THEN interval '1 minute'
                            ELSE interval '0 minutes' END AS t
                 FROM local
             )
             SELECT t::date-date '1970-01-01',
                    (extract(hour FROM t)*60+extract(minute FROM t))::integer
             FROM rounded",
        )
        .bind(not_before_utc)
        .fetch_one(&mut *connection)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let now = MoscowOpeningMinute::new(day, minute)?;
        let Some(slot) = policy.first_slot_at_or_after(anchor_day, now, cap)? else {
            return Ok(None);
        };
        if !(0..=LAST_ORDINAL_DAY).contains(&slot.day()) {
            return Err(AuthorError::Invalid);
        }
        let utc: i64 = sqlx::query_scalar(
            "SELECT extract(epoch FROM (
                 (((date '1970-01-01'+$1::integer)::timestamp)
                    + make_interval(mins=>$2::integer)) AT TIME ZONE 'Europe/Moscow'
             ))::bigint",
        )
        .bind(slot.day())
        .bind(slot.minute())
        .fetch_one(&mut *connection)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if !(not_before_utc..=LAST_UNIX_SECOND).contains(&utc) {
            return Err(AuthorError::Invalid);
        }
        Ok(Some(utc))
    }
}
