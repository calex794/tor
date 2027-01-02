//! SUBSCRIBER-LOYALTY-01: indexed tenure and grace on canonical E-05 periods.
use super::{CreatorFollowError, PgCreatorFollows};
use sqlx::{postgres::PgRow, Postgres, Row, Transaction};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CreatorLoyaltyState {
    pub period_id: i64,
    pub active: bool,
    pub active_seconds: i64,
    pub restore_seconds_remaining: Option<i64>,
    pub loyalty_root_period_id: i64,
}

impl CreatorLoyaltyState {
    pub(super) fn from_row(row: &PgRow) -> Result<Option<Self>, CreatorFollowError> {
        let Some(period_id) = row.try_get::<Option<i64>, _>("period_id")? else {
            return Ok(None);
        };
        Ok(Some(Self {
            period_id,
            active: row.try_get("active")?,
            active_seconds: row.try_get("active_seconds")?,
            restore_seconds_remaining: row.try_get("restore_seconds_remaining")?,
            loyalty_root_period_id: row.try_get("loyalty_root_period_id")?,
        }))
    }
}

// All current mutation paths hold the follower's existing user-row fence
// before invoking this helper. Read the clock only after that fence. The
// active unique index remains authoritative; never reopen a closed interval
// because release-feed eligibility must exclude every unfollow gap.
pub(super) async fn start_period(
    tx: &mut Transaction<'_, Postgres>,
    follower: i64,
    creator: i64,
    source_book_id: Option<i64>,
    expected_restore: Option<i64>,
) -> Result<(), CreatorFollowError> {
    let source_kind = if source_book_id.is_some() {
        "book_page"
    } else {
        "profile"
    };
    let accepted: bool = sqlx::query_scalar(
        "WITH observed AS MATERIALIZED (SELECT clock_timestamp() AS at),
         previous AS MATERIALIZED (
             SELECT id,started_at,ended_at,restore_allowed,
                    prior_active_microseconds,loyalty_root_period_id
             FROM creator_follow_periods
             WHERE follower_user_id=$1 AND creator_user_id=$2
             ORDER BY id DESC LIMIT 1
         ), candidate AS (
             SELECT o.at, p.*,
                    COALESCE(p.restore_allowed
                      AND tor_creator_follow_can_restore(p.ended_at,o.at),FALSE) AS restore
             FROM observed o LEFT JOIN previous p ON TRUE
         ), inserted AS (
         INSERT INTO creator_follow_periods
             (follower_user_id,creator_user_id,source_book_id,source_kind,
              started_at,prior_active_microseconds,loyalty_root_period_id)
         SELECT $1,$2,$3,$4,at,
                CASE WHEN restore THEN prior_active_microseconds +
                    (EXTRACT(EPOCH FROM (ended_at-started_at))*1000000)::bigint
                    ELSE 0 END,
                CASE WHEN restore THEN COALESCE(loyalty_root_period_id,id)
                    ELSE NULL END
         FROM candidate WHERE (id IS NULL OR ended_at IS NOT NULL)
             AND ($5::bigint IS NULL OR (id=$5 AND restore))
         ON CONFLICT (follower_user_id,creator_user_id) WHERE ended_at IS NULL
         DO NOTHING RETURNING id
         )
         SELECT EXISTS(SELECT 1 FROM inserted)
            OR EXISTS(SELECT 1 FROM candidate WHERE id IS NOT NULL AND ended_at IS NULL)",
    )
    .bind(follower)
    .bind(creator)
    .bind(source_book_id)
    .bind(source_kind)
    .bind(expected_restore)
    .fetch_one(&mut **tx)
    .await?;
    if accepted {
        Ok(())
    } else {
        Err(CreatorFollowError::Conflict)
    }
}

impl PgCreatorFollows {
    /// Actor-private display projection, not purchase authorization. None
    /// means no active subscription or restorable period. Closed tenure is
    /// frozen; use elapsed integer seconds for threshold display.
    pub async fn loyalty_state(
        &self,
        follower: i64,
        creator: i64,
    ) -> Result<Option<CreatorLoyaltyState>, CreatorFollowError> {
        if follower <= 0 || creator <= 0 || follower == creator {
            return Err(CreatorFollowError::Invalid);
        }
        let row = sqlx::query(
            "SELECT * FROM tor_creator_follow_loyalty_state($1,$2,statement_timestamp())",
        )
        .bind(follower)
        .bind(creator)
        .fetch_optional(&self.pool)
        .await?;
        match row {
            Some(row) => CreatorLoyaltyState::from_row(&row),
            None => Ok(None),
        }
    }
}
