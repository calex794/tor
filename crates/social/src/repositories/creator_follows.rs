//! E-05: creator subscriptions with separate historical periods.
//! Book-derived follows verify the current B owner; profile follows
//! target the active user account directly, never a cover credit.
#![forbid(unsafe_code)]

mod loyalty;
pub use loyalty::CreatorLoyaltyState;

use sqlx::{PgPool, Row};

#[derive(Clone)]
pub struct PgCreatorFollows {
    pool: PgPool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreatorFollowError {
    Invalid,
    NotFound,
    Forbidden,
    Conflict,
    Unavailable,
}

impl From<sqlx::Error> for CreatorFollowError {
    fn from(_: sqlx::Error) -> Self {
        Self::Unavailable
    }
}

/// One HTTP book-detail read projection. B still authorizes the book itself
/// before this query; mutation handlers re-check their own rights.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BookPageFollowState {
    pub following_book: bool,
    pub is_owner: bool,
    pub creator_user_id: Option<i64>,
    pub following_creator: bool,
    pub creator_loyalty: Option<CreatorLoyaltyState>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowedCreator {
    pub period_id: i64,
    pub creator_user_id: i64,
    pub display_name: String,
    pub started_day: String,
    pub source_book: Option<(i64, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedCreator {
    pub creator: FollowedCreator,
    pub loyalty: CreatorLoyaltyState,
}

impl PgCreatorFollows {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Read only: replace four separate HTTP projections with one consistent
    /// PostgreSQL snapshot, without caching a session or changing POST guards.
    /// Each predicate mirrors the previous book-follow, B-owned authoring and
    /// creator-follow lookups. Never use this snapshot to authorize mutations.
    pub async fn book_page_follow_state(
        &self,
        reader_user_id: i64,
        book_id: i64,
    ) -> Result<BookPageFollowState, CreatorFollowError> {
        if reader_user_id <= 0 || book_id <= 0 {
            return Err(CreatorFollowError::Invalid);
        }
        let row = sqlx::query(
            "WITH creator AS MATERIALIZED (
                SELECT b.owner_user_id FROM books AS b
                WHERE b.id=$2 AND b.owner_user_id IS NOT NULL
                  AND b.visibility='public' AND b.visibility_status='active'
                  AND NOT b.admin_hold AND NOT b.is_deleted
                  AND EXISTS (
                      SELECT 1 FROM book_members AS m WHERE m.book_id=b.id
                        AND m.user_id=b.owner_user_id AND m.role='owner' AND m.is_active
                  )
             )
             SELECT
               EXISTS (SELECT 1 FROM reader_book_follows AS f
                       WHERE f.user_id=$1 AND f.book_id=$2) AS following_book,
               EXISTS (SELECT 1 FROM books AS b
                       WHERE b.id=$2 AND b.owner_user_id=$1
                         AND NOT b.is_deleted AND NOT b.admin_hold) AS is_owner,
               (SELECT owner_user_id FROM creator) AS creator_user_id,
               COALESCE(loyalty.active,FALSE) AS following_creator,loyalty.*
             FROM (SELECT 1) AS snapshot
             LEFT JOIN LATERAL tor_creator_follow_loyalty_state(
                 $1,(SELECT owner_user_id FROM creator),statement_timestamp()
             ) AS loyalty ON TRUE",
        )
        .bind(reader_user_id)
        .bind(book_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(BookPageFollowState {
            following_book: row.try_get("following_book")?,
            is_owner: row.try_get("is_owner")?,
            creator_user_id: row.try_get("creator_user_id")?,
            following_creator: row.try_get("following_creator")?,
            creator_loyalty: CreatorLoyaltyState::from_row(&row)?,
        })
    }

    /// One live A-session lookup and all B-owned display predicates in a
    /// single SQL statement. Unlike a previously verified HTTP actor, this
    /// query observes revocation/expiry as of the follow-controls snapshot.
    /// POST handlers still independently enforce live authority and CSRF.
    pub async fn book_page_follow_state_for_session(
        &self,
        session_digest: &[u8; 32],
        book_id: i64,
    ) -> Result<Option<(i64, BookPageFollowState)>, CreatorFollowError> {
        if book_id <= 0 {
            return Err(CreatorFollowError::Invalid);
        }
        let row = sqlx::query(
            "WITH viewer AS MATERIALIZED (
                SELECT u.id FROM sessions AS s
                JOIN users AS u ON u.id=s.user_id
                WHERE s.token_hash=$1::bytea AND s.revoked_at IS NULL
                  AND s.expires_at>now() AND u.account_state='active'
             ), creator AS MATERIALIZED (
                SELECT b.owner_user_id FROM books AS b
                WHERE b.id=$2 AND b.owner_user_id IS NOT NULL
                  AND b.visibility='public' AND b.visibility_status='active'
                  AND NOT b.admin_hold AND NOT b.is_deleted
                  AND EXISTS (
                      SELECT 1 FROM book_members AS m WHERE m.book_id=b.id
                        AND m.user_id=b.owner_user_id AND m.role='owner' AND m.is_active
                  )
             )
             SELECT viewer.id AS reader_user_id,
               EXISTS (SELECT 1 FROM reader_book_follows AS f
                       WHERE f.user_id=viewer.id AND f.book_id=$2) AS following_book,
               EXISTS (SELECT 1 FROM books AS b
                       WHERE b.id=$2 AND b.owner_user_id=viewer.id
                         AND NOT b.is_deleted AND NOT b.admin_hold) AS is_owner,
               (SELECT owner_user_id FROM creator) AS creator_user_id,
               COALESCE(loyalty.active,FALSE) AS following_creator,loyalty.*
             FROM viewer
             LEFT JOIN LATERAL tor_creator_follow_loyalty_state(
                 viewer.id,(SELECT owner_user_id FROM creator),statement_timestamp()
             ) AS loyalty ON TRUE",
        )
        .bind(session_digest.as_slice())
        .bind(book_id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| {
            Ok((
                row.try_get("reader_user_id")?,
                BookPageFollowState {
                    following_book: row.try_get("following_book")?,
                    is_owner: row.try_get("is_owner")?,
                    creator_user_id: row.try_get("creator_user_id")?,
                    following_creator: row.try_get("following_creator")?,
                    creator_loyalty: CreatorLoyaltyState::from_row(&row)?,
                },
            ))
        })
        .transpose()
    }

    pub async fn creator_for_public_book(
        &self,
        book_id: i64,
    ) -> Result<Option<i64>, CreatorFollowError> {
        if book_id <= 0 {
            return Err(CreatorFollowError::Invalid);
        }
        Ok(sqlx::query_scalar(
            "SELECT b.owner_user_id FROM books AS b
             WHERE b.id=$1 AND b.owner_user_id IS NOT NULL
               AND b.visibility='public' AND b.visibility_status='active' AND NOT b.admin_hold AND NOT b.is_deleted
               AND EXISTS (
                   SELECT 1 FROM book_members AS m WHERE m.book_id=b.id
                     AND m.user_id=b.owner_user_id AND m.role='owner' AND m.is_active
               )",
        )
        .bind(book_id)
        .fetch_optional(&self.pool)
        .await?)
    }

    pub async fn is_following(
        &self,
        follower: i64,
        creator: i64,
    ) -> Result<bool, CreatorFollowError> {
        if follower <= 0 || creator <= 0 {
            return Err(CreatorFollowError::Invalid);
        }
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (
                SELECT 1 FROM creator_follow_periods
                WHERE follower_user_id=$1 AND creator_user_id=$2 AND ended_at IS NULL
             )",
        )
        .bind(follower)
        .bind(creator)
        .fetch_one(&self.pool)
        .await?)
    }

    /// Starts a new active period, restores eligible frozen tenure, or
    /// preserves an already active period on retry. The web tier supplies the actor.
    pub async fn follow_from_book(
        &self,
        follower: i64,
        book_id: i64,
    ) -> Result<i64, CreatorFollowError> {
        self.follow_from_book_with_restore(follower, book_id, None)
            .await
    }

    pub async fn follow_from_book_with_restore(
        &self,
        follower: i64,
        book_id: i64,
        expected_restore: Option<i64>,
    ) -> Result<i64, CreatorFollowError> {
        if follower <= 0 || book_id <= 0 || expected_restore.is_some_and(|id| id <= 0) {
            return Err(CreatorFollowError::Invalid);
        }
        let mut tx = self.pool.begin().await?;
        // Serializing the reader's own follow commands also fences rapid
        // follow/unfollow/re-follow requests across browsers.
        let actor: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM users WHERE id=$1 AND account_state='active' FOR UPDATE",
        )
        .bind(follower)
        .fetch_optional(&mut *tx)
        .await?;
        if actor.is_none() {
            return Err(CreatorFollowError::Invalid);
        }
        let creator: Option<i64> = sqlx::query_scalar(
            "SELECT b.owner_user_id FROM books AS b
             JOIN users viewer ON viewer.id=$2 AND viewer.account_state='active'
             WHERE b.id=$1 AND b.owner_user_id IS NOT NULL
               AND b.visibility='public' AND b.visibility_status='active' AND NOT b.admin_hold AND NOT b.is_deleted
               AND (b.access_level='basic'
                 OR (b.access_level='adult' AND viewer.adult_enabled)
                 OR (b.access_level='pro_adult' AND EXISTS (
                     SELECT 1 FROM user_level_grants age
                     WHERE age.user_id=viewer.id AND age.level='pro_adult'
                       AND age.is_active FOR SHARE OF age))
                 OR EXISTS (
                     SELECT 1 FROM account_roles role
                     WHERE role.user_id=viewer.id AND role.role='administrator'
                       AND role.is_active FOR SHARE OF role))
               AND EXISTS (
                   SELECT 1 FROM book_members AS m WHERE m.book_id=b.id
                     AND m.user_id=b.owner_user_id AND m.role='owner' AND m.is_active
               )
             FOR SHARE OF b",
        )
        .bind(book_id)
        .bind(follower)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(creator) = creator else {
            return Err(CreatorFollowError::NotFound);
        };
        if follower == creator {
            return Err(CreatorFollowError::Forbidden);
        }
        loyalty::start_period(&mut tx, follower, creator, Some(book_id), expected_restore).await?;
        tx.commit().await?;
        Ok(creator)
    }

    /// NEwBOO S014: a public profile is an account relationship, not a
    /// Book entitlement. Lock both user rows by id to serialize role changes
    /// and opposite-direction follow operations without a lock-order cycle.
    /// An existing active period retains its original source and start date.
    pub async fn follow_profile(
        &self,
        follower: i64,
        creator: i64,
    ) -> Result<i64, CreatorFollowError> {
        self.follow_profile_with_restore(follower, creator, None).await
    }

    pub async fn follow_profile_with_restore(
        &self,
        follower: i64,
        creator: i64,
        expected_restore: Option<i64>,
    ) -> Result<i64, CreatorFollowError> {
        if follower <= 0 || creator <= 0 || expected_restore.is_some_and(|id| id <= 0) {
            return Err(CreatorFollowError::Invalid);
        }
        if follower == creator {
            return Err(CreatorFollowError::Invalid);
        }
        let mut tx = self.pool.begin().await?;
        let rows = sqlx::query(
            "SELECT id, account_state FROM users
             WHERE id=ANY($1::bigint[]) ORDER BY id FOR UPDATE",
        )
        .bind(vec![follower, creator])
        .fetch_all(&mut *tx)
        .await?;
        let mut follower_active = false;
        let mut creator_active = false;
        for row in rows {
            let id: i64 = row.try_get("id")?;
            let state: String = row.try_get("account_state")?;
            if id == follower {
                follower_active = state == "active";
            } else if id == creator {
                creator_active = state == "active";
            }
        }
        if !follower_active {
            return Err(CreatorFollowError::Invalid);
        }
        if !creator_active {
            return Err(CreatorFollowError::NotFound);
        }
        loyalty::start_period(&mut tx, follower, creator, None, expected_restore).await?;
        tx.commit().await?;
        Ok(creator)
    }

    /// Unfollow by creator id, not current owner of an old source Book:
    /// a transferred/hidden/removed source must not strand the follower.
    pub async fn unfollow(&self, follower: i64, creator: i64) -> Result<(), CreatorFollowError> {
        self.close_period(follower, creator, None).await
    }

    /// The confirmation binds a physical active period. A stale browser tab
    /// must never close a newer subscription that the reader restored.
    pub async fn unfollow_confirmed(
        &self,
        follower: i64,
        creator: i64,
        period_id: i64,
    ) -> Result<(), CreatorFollowError> {
        self.close_period(follower, creator, Some(period_id)).await
    }

    async fn close_period(
        &self,
        follower: i64,
        creator: i64,
        expected: Option<i64>,
    ) -> Result<(), CreatorFollowError> {
        if follower <= 0 || creator <= 0 || expected.is_some_and(|id| id <= 0) {
            return Err(CreatorFollowError::Invalid);
        }
        let mut tx = self.pool.begin().await?;
        let actor: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE id=$1 FOR UPDATE")
            .bind(follower)
            .fetch_optional(&mut *tx)
            .await?;
        if actor.is_none() {
            return Err(CreatorFollowError::Invalid);
        }
        if let Some(expected) = expected {
            let latest: Option<i64> = sqlx::query_scalar(
                "SELECT id FROM creator_follow_periods
                 WHERE follower_user_id=$1 AND creator_user_id=$2
                 ORDER BY id DESC LIMIT 1",
            )
            .bind(follower)
            .bind(creator)
            .fetch_optional(&mut *tx)
            .await?;
            if latest != Some(expected) {
                return Err(CreatorFollowError::Conflict);
            }
        }
        sqlx::query(
            "UPDATE creator_follow_periods
             SET ended_at=GREATEST(started_at,clock_timestamp()), restore_allowed=TRUE
             WHERE follower_user_id=$1 AND creator_user_id=$2 AND ended_at IS NULL",
        )
        .bind(follower)
        .bind(creator)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Keyset paged, actor-private list. Creator follow periods remain visible
    /// after Book age revocation, but source Book names require live B age rights
    /// in the same SQL statement. Pending-deletion and legacy NULL tiers never leak.
    /// Suspended accounts are excluded from the private listing.
    pub async fn list_active(
        &self,
        follower: i64,
        after: Option<i64>,
    ) -> Result<Vec<FollowedCreator>, CreatorFollowError> {
        Ok(self
            .list_periods(follower, after, false)
            .await?
            .into_iter()
            .map(|row| row.creator)
            .collect())
    }

    pub async fn list_manageable(
        &self,
        follower: i64,
        after: Option<i64>,
    ) -> Result<Vec<ManagedCreator>, CreatorFollowError> {
        self.list_periods(follower, after, true).await
    }

    async fn list_periods(
        &self,
        follower: i64,
        after: Option<i64>,
        include_restore: bool,
    ) -> Result<Vec<ManagedCreator>, CreatorFollowError> {
        if follower <= 0 || after.is_some_and(|cursor| cursor <= 0) {
            return Err(CreatorFollowError::Invalid);
        }
        let rows = sqlx::query(
            "SELECT p.id AS period_id, p.creator_user_id,
                    p.ended_at IS NULL AS active,
                    (p.prior_active_microseconds +
                      (EXTRACT(EPOCH FROM
                        (COALESCE(p.ended_at,GREATEST(p.started_at,statement_timestamp()))-p.started_at))
                        *1000000)::bigint)/1000000 AS active_seconds,
                    CASE WHEN p.ended_at IS NOT NULL THEN
                        CEIL(EXTRACT(EPOCH FROM
                          (interval '24 hours'-(statement_timestamp()-p.ended_at))))::bigint
                    END AS restore_seconds_remaining,
                    COALESCE(p.loyalty_root_period_id,p.id) AS loyalty_root_period_id,
                    u.display_name,
                    to_char(p.started_at AT TIME ZONE 'UTC','YYYY-MM-DD') AS started_day,
                    b.id AS source_book_id,b.title AS source_book_title
             FROM creator_follow_periods AS p
             JOIN users AS u ON u.id=p.creator_user_id
             JOIN users AS viewer ON viewer.id=p.follower_user_id
                  AND viewer.account_state='active'
             LEFT JOIN books AS b ON b.id=p.source_book_id
                  AND b.visibility='public' AND b.visibility_status='active'
                  AND b.lifecycle_status<>'pending_deletion'
                  AND NOT b.admin_hold AND NOT b.is_deleted
                  AND (b.access_level='basic'
                    OR (b.access_level='adult' AND viewer.adult_enabled)
                    OR (b.access_level='pro_adult' AND EXISTS (
                        SELECT 1 FROM user_level_grants age
                        WHERE age.user_id=viewer.id AND age.level='pro_adult'
                          AND age.is_active))
                    OR EXISTS (
                        SELECT 1 FROM account_roles role
                        WHERE role.user_id=viewer.id AND role.role='administrator'
                          AND role.is_active))
             WHERE p.follower_user_id=$1
               AND (p.ended_at IS NULL OR (
                   $3::boolean AND u.account_state='active' AND p.restore_allowed
                   AND p.ended_at>statement_timestamp()-interval '24 hours'
                   AND tor_creator_follow_can_restore(p.ended_at,statement_timestamp())
                   AND NOT EXISTS (
                       SELECT 1 FROM creator_follow_periods AS newer
                       WHERE newer.follower_user_id=p.follower_user_id
                         AND newer.creator_user_id=p.creator_user_id AND newer.id>p.id
                   )
               ))
                 AND ($2::bigint IS NULL OR p.id<$2)
             ORDER BY p.id DESC LIMIT 21",
        )
        .bind(follower)
        .bind(after)
        .bind(include_restore)
        .fetch_all(&self.pool)
        .await?;
        let mut creators = Vec::with_capacity(rows.len());
        for row in rows {
            let book_id: Option<i64> = row.try_get("source_book_id")?;
            let book_title: Option<String> = row.try_get("source_book_title")?;
            creators.push(ManagedCreator {
                creator: FollowedCreator {
                    period_id: row.try_get("period_id")?,
                    creator_user_id: row.try_get("creator_user_id")?,
                    display_name: row.try_get("display_name")?,
                    started_day: row.try_get("started_day")?,
                    source_book: book_id.zip(book_title),
                },
                loyalty: CreatorLoyaltyState::from_row(&row)?
                    .ok_or(CreatorFollowError::Unavailable)?,
            });
        }
        Ok(creators)
    }
}
