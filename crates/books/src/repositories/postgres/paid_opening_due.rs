//! Persist the next exact occurrence without activating an opening worker.
use super::PgAuthoring;
use crate::services::{
    authoring::AuthorError, paid_free_opening::OpeningCap,
    paid_opening_selection::EffectivePaidOpening,
};
use sqlx::{Postgres, Transaction};

const MAX_TARGET_COLLISIONS: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PreparedPaidOpeningSlot {
    pub book_id: i64,
    pub policy_revision: i64,
    pub target_unix: i64,
    pub planned_chapters: i32,
}

impl PgAuthoring {
    pub async fn prepare_paid_opening_due_slot(
        tx: &mut Transaction<'_, Postgres>,
        expected: EffectivePaidOpening,
    ) -> Result<Option<PreparedPaidOpeningSlot>, AuthorError> {
        Self::prepare_paid_opening_due_slot_inner(tx, expected, None).await
    }

    /// Deterministic isolated PG witness. Normal callers use live DB clock.
    #[doc(hidden)]
    pub async fn prepare_paid_opening_due_slot_at(
        tx: &mut Transaction<'_, Postgres>,
        expected: EffectivePaidOpening,
        now_utc: i64,
    ) -> Result<Option<PreparedPaidOpeningSlot>, AuthorError> {
        if !(0..=253_402_300_799).contains(&now_utc) {
            return Err(AuthorError::Invalid);
        }
        Self::prepare_paid_opening_due_slot_inner(tx, expected, Some(now_utc)).await
    }

    async fn prepare_paid_opening_due_slot_inner(
        tx: &mut Transaction<'_, Postgres>,
        expected: EffectivePaidOpening,
        now_utc: Option<i64>,
    ) -> Result<Option<PreparedPaidOpeningSlot>, AuthorError> {
        let (_, config) = expected.execution_source().ok_or(AuthorError::Conflict)?;
        if let Some(now) = now_utc {
            Self::prepare_paid_opening_authorization_at(tx, expected, now).await?;
        }
        let execution = Self::prepare_paid_opening_execution(tx, expected).await?;
        let cap = OpeningCap::from_setting(execution.remaining)?;
        let planned_chapters =
            i32::try_from(expected.budget(0, cap)).map_err(|_| AuthorError::Invalid)?;
        if planned_chapters == 0 {
            return Ok(None);
        }
        let authorization = execution.authorization;
        let book_id = authorization.stamp.book_id;
        let policy_revision = authorization.id;
        let open: Option<(i64, i32)> = sqlx::query_as(
            "SELECT extract(epoch FROM target_at)::bigint,planned_chapters
             FROM book_paid_free_opening_slots WHERE book_id=$1 AND policy_revision=$2
               AND closed_at IS NULL AND policy_invalidated_at IS NULL
             ORDER BY target_at LIMIT 1",
        )
        .bind(book_id)
        .bind(policy_revision)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if let Some((target_unix, planned_chapters)) = open {
            // An earlier decision, including an overdue leased occurrence,
            // survives subsequent planning and worker restarts unchanged.
            return Ok(Some(PreparedPaidOpeningSlot {
                book_id,
                policy_revision,
                target_unix,
                planned_chapters,
            }));
        }

        // Releasing a finished occurrence or starting after a long pause
        // does not backdate fresh work. The anchor stays fixed across misses.
        let mut not_before: i64 = sqlx::query_scalar(
            "SELECT GREATEST(
                 COALESCE($3::bigint,floor(extract(epoch FROM clock_timestamp()))::bigint),
                 COALESCE(floor(extract(epoch FROM max(target_at)))::bigint+1, 0)
             )
             FROM book_paid_free_opening_slots WHERE book_id=$1 AND policy_revision=$2",
        )
        .bind(book_id)
        .bind(policy_revision)
        .bind(now_utc)
        .fetch_one(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        for _ in 0..MAX_TARGET_COLLISIONS {
            let Some(target_unix) = Self::plan_paid_free_opening_on(
                &mut **tx,
                config.policy,
                authorization.anchor_day,
                not_before,
                cap,
            )
            .await?
            else {
                return Ok(None);
            };
            let taken: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM book_paid_free_opening_slots
                 WHERE book_id=$1 AND target_at=to_timestamp($2::bigint::double precision))",
            )
            .bind(book_id)
            .bind(target_unix)
            .fetch_one(&mut **tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
            if taken {
                // A new revision cannot reuse a target belonging to an older
                // completed or invalidated occurrence.
                not_before = target_unix.checked_add(1).ok_or(AuthorError::Invalid)?;
                continue;
            }
            Self::persist_paid_opening_slot(
                tx,
                book_id,
                policy_revision,
                target_unix,
                planned_chapters,
            )
            .await?;
            return Ok(Some(PreparedPaidOpeningSlot {
                book_id,
                policy_revision,
                target_unix,
                planned_chapters,
            }));
        }
        Err(AuthorError::Conflict)
    }
}
