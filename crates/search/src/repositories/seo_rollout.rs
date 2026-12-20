//! S060. The reviewed environment is the preparation target. Once pinned,
//! the chapter sitemap keeps its last accepted generation across restarts.
//! Neither this pointer nor a successful audit grants access to a chapter.
use super::{seo_chapter_evidence::verified_from, PgSearch, SearchError};
use serde::Serialize;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct SeoRollout {
    pub revision: i64,
    pub active: i64,
    pub previous: Option<i64>,
    pub configured: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SeoSwitch {
    Activate,
    Rollback,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SeoSwitchError {
    Forbidden,
    Conflict,
    Empty,
    Incomplete,
    Unavailable,
}

fn unavailable(_: sqlx::Error) -> SeoSwitchError {
    SeoSwitchError::Unavailable
}

impl PgSearch {
    /// Preserve existing behavior until the operator explicitly adopts the
    /// active renderer. Missing table / database failure is never a fallback.
    pub async fn seo_rollout(&self, configured: i64) -> Result<SeoRollout, SearchError> {
        if self.viewer_digest.is_some() || configured <= 0 {
            return Err(SearchError::Invalid);
        }
        let row: Option<(i64, i64, Option<i64>)> = sqlx::query_as(
            "SELECT revision,active_generation,previous_generation
             FROM seo_chapter_rollout WHERE singleton",
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        let (revision, active, previous) = row.unwrap_or((0, configured, None));
        Ok(SeoRollout {
            revision,
            active,
            previous,
            configured,
        })
    }

    /// Compare exact live URL sets in a single snapshot. One missing URL
    /// blocks activation even when unrelated additions keep the count equal.
    pub async fn switch_seo_generation(
        &self,
        digest: &[u8; 32],
        configured: i64,
        target: i64,
        expected: i64,
        action: SeoSwitch,
    ) -> Result<SeoRollout, SeoSwitchError> {
        use SeoSwitchError::{Conflict, Empty, Forbidden, Incomplete};
        if self.viewer_digest.is_some() || configured <= 0 || target <= 0 || expected < 0 {
            return Err(Conflict);
        }
        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        sqlx::query("SET LOCAL statement_timeout = '4s'")
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
        sqlx::query("SET LOCAL jit = off")
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
        let actor: i64 = sqlx::query_scalar(
            "SELECT s.user_id FROM sessions s
             JOIN users u ON u.id=s.user_id
             JOIN account_roles r ON r.user_id=u.id
             WHERE s.token_hash=$1 AND s.revoked_at IS NULL
               AND s.expires_at>clock_timestamp() AND u.account_state='active'
               AND r.role='administrator' AND r.is_active FOR SHARE OF s,u,r",
        )
        .bind(digest.as_slice())
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?
        .ok_or(Forbidden)?;
        sqlx::query(
            "INSERT INTO seo_chapter_rollout(revision,active_generation)
             VALUES(0,$1) ON CONFLICT(singleton) DO NOTHING",
        )
        .bind(configured)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
        let (revision, active, previous): (i64, i64, Option<i64>) = sqlx::query_as(
            "SELECT revision,active_generation,previous_generation
             FROM seo_chapter_rollout WHERE singleton FOR UPDATE",
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(unavailable)?;
        if revision != expected || (revision > 0 && active == target) {
            return Err(Conflict);
        }
        let operation = match action {
            SeoSwitch::Activate if target == configured => "activate",
            SeoSwitch::Rollback if Some(target) == previous => "rollback",
            _ => return Err(Conflict),
        };
        let sql = format!(
            "WITH candidate AS MATERIALIZED (SELECT c.id {}),
                  current_map AS (SELECT c.id {} AND $1<>$2)
             SELECT COUNT(*),COALESCE(MAX(id),0),
                    EXISTS(SELECT id FROM current_map EXCEPT SELECT id FROM candidate)
             FROM candidate",
            verified_from("$1"),
            verified_from("$2"),
        );
        let (count, maximum, missing): (i64, i64, bool) =
            sqlx::query_as(sqlx::AssertSqlSafe(sql))
                .bind(target)
                .bind(active)
                .fetch_one(&mut *tx)
                .await
                .map_err(unavailable)?;
        if count == 0 {
            return Err(Empty);
        }
        if maximum > 100_000_000 || (action == SeoSwitch::Activate && missing) {
            return Err(Incomplete);
        }
        // Rollback may intentionally drop links unique to the newer version.
        // Old evidence still has to pass the same ACL, identity and expiry.
        let previous = (active != target).then_some(active);
        let revision: i64 = sqlx::query_scalar(
            "UPDATE seo_chapter_rollout SET revision=revision+1,
                 active_generation=$1,previous_generation=$2
             WHERE singleton AND revision=$3
               AND EXISTS(SELECT 1 FROM sessions WHERE token_hash=$4
                          AND revoked_at IS NULL AND expires_at>clock_timestamp())
             RETURNING revision",
        )
        .bind(target)
        .bind(previous)
        .bind(expected)
        .bind(digest.as_slice())
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?
        .ok_or(Conflict)?;
        sqlx::query(
            "INSERT INTO seo_chapter_rollout_audit
             (revision,actor_id,operation,old_generation,new_generation,verified_count)
             VALUES($1,$2,$3,$4,$5,$6)",
        )
        .bind(revision)
        .bind(actor)
        .bind(operation)
        .bind(active)
        .bind(target)
        .bind(count)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        Ok(SeoRollout {
            revision,
            active: target,
            previous,
            configured,
        })
    }
}
