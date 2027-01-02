//! F-owned persisted share policy for organic reader-end Books.
//! A policy read never collects viewer activity or grants access to a Book.
use super::*;
use crate::services::reader_end_shelf::ShelfSharePolicy;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ShelfShareSnapshot {
    pub revision: i64,
    pub policy: ShelfSharePolicy,
}

impl PgRecommendations {
    /// One authoritative version per request; explicit 0% is never replaced by
    /// stale defaults. The administrator CAS owns changes, not this read path.
    pub async fn shelf_share_policy(&self) -> Result<ShelfShareSnapshot, FeedbackError> {
        let values: (i64, i16, i16, i16, i16, i16, i16) = tokio::time::timeout(
            Duration::from_millis(500),
            sqlx::query_as(
                "SELECT revision, author_pct, teammate_pct, other_authors_pct,
                        no_team_author_pct, no_team_other_authors_pct, editorial_limit
                 FROM rec_shelf_share_policy WHERE singleton",
            )
            .fetch_one(&self.pool),
        )
        .await
        .map_err(|_| FeedbackError::Unavailable)??;
        let policy = ShelfSharePolicy::validated(
            [
                i32::from(values.1),
                i32::from(values.2),
                i32::from(values.3),
            ],
            [i32::from(values.4), i32::from(values.5)],
        )
        .and_then(|policy| policy.with_editorial_limit(i32::from(values.6)))
        .map_err(|_| FeedbackError::Unavailable)?;
        Ok(ShelfShareSnapshot {
            revision: values.0,
            policy,
        })
    }

    /// Commit an administrator-approved policy in one CAS transaction.
    /// The SQL SECURITY DEFINER function revalidates the live A session and
    /// role; this API never trusts a caller-supplied actor id.
    pub async fn set_shelf_share_policy(
        &self,
        session_digest: &[u8; 32],
        expected_revision: i64,
        with_team: [i32; 3],
        without_team: [i32; 2],
    ) -> Result<ShelfShareSnapshot, FeedbackError> {
        self.set_shelf_share_policy_with_limit(
            session_digest, expected_revision, with_team, without_team, None,
        ).await
    }

    /// The new and legacy writers share one compare-and-swap and audit.
    /// None preserves the current cap for an older caller.
    pub async fn set_shelf_share_policy_with_limit(
        &self,
        session_digest: &[u8; 32],
        expected_revision: i64,
        with_team: [i32; 3],
        without_team: [i32; 2],
        editorial_limit: Option<i32>,
    ) -> Result<ShelfShareSnapshot, FeedbackError> {
        let policy = ShelfSharePolicy::validated(with_team, without_team)
            .map_err(|_| FeedbackError::Invalid)?;
        if expected_revision < 1
            || editorial_limit.is_some_and(|limit| !(0..=4).contains(&limit))
        {
            return Err(FeedbackError::Invalid);
        }
        let transaction = async {
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET LOCAL lock_timeout='75ms'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL statement_timeout='750ms'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SELECT set_config('tor.rec_share_session',encode($1::bytea,'hex'),true)")
                .bind(session_digest.as_slice())
                .execute(&mut *tx)
                .await?;
            let revision =
                sqlx::query_scalar::<_, i64>("SELECT rec_shelf_share_update_with_limit($1,$2,$3,$4,$5,$6,$7)")
                    .bind(expected_revision)
                    .bind(with_team[0])
                    .bind(with_team[1])
                    .bind(with_team[2])
                    .bind(without_team[0])
                    .bind(without_team[1])
                    .bind(editorial_limit)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(|error| {
                        match error
                            .as_database_error()
                            .and_then(|db| db.code())
                            .as_deref()
                        {
                            Some("42501") => FeedbackError::Forbidden,
                            Some("22023") => FeedbackError::Invalid,
                            Some("P4090") => FeedbackError::Conflict,
                            _ => FeedbackError::Unavailable,
                        }
                    })?;
            // The UPDATE lock is held until commit; the returned snapshot
            // therefore contains the actual cap, including for legacy writers.
            let cap: i16 = sqlx::query_scalar(
                "SELECT editorial_limit FROM rec_shelf_share_policy WHERE singleton AND revision=$1",
            )
            .bind(revision)
            .fetch_one(&mut *tx)
            .await?;
            let policy = policy.with_editorial_limit(i32::from(cap))
                .map_err(|_| FeedbackError::Unavailable)?;
            tx.commit().await.map_err(FeedbackError::from)?;
            Ok::<_, FeedbackError>(ShelfShareSnapshot { revision, policy })
        };
        tokio::time::timeout(Duration::from_millis(950), transaction)
            .await
            .map_err(|_| FeedbackError::Unavailable)?
    }
}

/// Bounded administrative snapshots; no reader or impression identifiers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShelfShareAuditRow {
    pub revision: i64,
    pub with_team: [u8; 3],
    pub without_team: [u8; 2],
    pub editorial_limit: u8,
    pub actor_user_id: Option<i64>,
    pub action: String,
    pub changed_at: String,
}

impl PgRecommendations {
    /// The audit is append-only. Keep the result finite and do not expose it to readers.
    pub async fn shelf_share_audit(&self) -> Result<Vec<ShelfShareAuditRow>, FeedbackError> {
        use sqlx::Row;
        let rows = sqlx::query(
            "SELECT revision,author_pct,teammate_pct,other_authors_pct,
                    no_team_author_pct,no_team_other_authors_pct,editorial_limit,actor_user_id,action,
                    to_char(changed_at AT TIME ZONE 'UTC',
                            'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS changed_at
             FROM rec_shelf_share_policy_audit ORDER BY revision DESC LIMIT 25",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|row| {
                let ordinary = [
                    i32::from(row.try_get::<i16, _>("author_pct")?),
                    i32::from(row.try_get::<i16, _>("teammate_pct")?),
                    i32::from(row.try_get::<i16, _>("other_authors_pct")?),
                ];
                let alone = [
                    i32::from(row.try_get::<i16, _>("no_team_author_pct")?),
                    i32::from(row.try_get::<i16, _>("no_team_other_authors_pct")?),
                ];
                let cap: i16 = row.try_get("editorial_limit")?;
                let policy = ShelfSharePolicy::validated(ordinary, alone)
                    .and_then(|policy| policy.with_editorial_limit(i32::from(cap)))
                    .map_err(|_| FeedbackError::Unavailable)?;
                Ok(ShelfShareAuditRow {
                    revision: row.try_get("revision")?,
                    with_team: policy.with_team(),
                    without_team: policy.without_team(),
                    editorial_limit: policy.editorial_limit(),
                    actor_user_id: row.try_get("actor_user_id")?,
                    action: row.try_get("action")?,
                    changed_at: row.try_get("changed_at")?,
                })
            })
            .collect()
    }

    /// Immutable audit revision used for rollback; it is never edited or deleted.
    pub async fn shelf_share_audit_policy(
        &self,
        revision: i64,
    ) -> Result<Option<ShelfSharePolicy>, FeedbackError> {
        if revision < 1 {
            return Err(FeedbackError::Invalid);
        }
        let values: Option<(i16, i16, i16, i16, i16, i16)> = sqlx::query_as(
            "SELECT author_pct,teammate_pct,other_authors_pct,
                    no_team_author_pct,no_team_other_authors_pct,editorial_limit
             FROM rec_shelf_share_policy_audit WHERE revision=$1",
        )
        .bind(revision)
        .fetch_optional(&self.pool)
        .await?;
        values
            .map(|v| {
                ShelfSharePolicy::validated(
                    [i32::from(v.0), i32::from(v.1), i32::from(v.2)],
                    [i32::from(v.3), i32::from(v.4)],
                )
                .and_then(|policy| policy.with_editorial_limit(i32::from(v.5)))
                .map_err(|_| FeedbackError::Unavailable)
            })
            .transpose()
    }
}
