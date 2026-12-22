//! Only a reviewed policy plus an explicit separate key admits account reach.
//! Draining previously committed receipts does not depend on either switch.
use super::*;
use crate::domain::flow_engine::audience::AccountReachKey;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

pub(super) struct Admission {
    key: AccountReachKey,
    until: RwLock<Option<Instant>>,
}

impl PgFlowEngine {
    #[must_use]
    pub fn with_account_reach(mut self, key: AccountReachKey) -> Self {
        self.reach = Some(Arc::new(Admission {
            key,
            until: RwLock::new(None),
        }));
        self
    }

    pub(super) fn reach_key(&self) -> Option<&AccountReachKey> {
        let state = self.reach.as_ref()?;
        let lease = state.until.read().ok()?;
        lease
            .is_some_and(|end| end > Instant::now())
            .then_some(&state.key)
    }

    pub fn reach_enabled(&self) -> bool {
        self.reach_key().is_some()
    }

    /// Cached only for page admission. Fail closed if maintenance stops,
    /// storage reaches its configured high-water mark or policy is missing.
    pub async fn refresh_reach(&self) -> Result<(), ExposureError> {
        let Some(state) = &self.reach else {
            return Ok(());
        };
        let enabled = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM public.flow_reach_policy
             WHERE singleton AND enabled AND valid_from_ms<=extract(epoch FROM now())*1000
             AND pg_total_relation_size('public.flow_reach_coverage')
                 +pg_total_relation_size('public.flow_reach_sketch') < max_bytes)",
        )
        .fetch_one(&self.pool)
        .await;
        let mut lease = state
            .until
            .write()
            .map_err(|_| ExposureError::Unavailable)?;
        *lease = None;
        if enabled? {
            *lease = Some(Instant::now() + Duration::from_secs(90));
        }
        Ok(())
    }

    /// Never change anonymous counters or erase a pending receipt. Binding
    /// expiry is independent of projection and the normal page reaper.
    pub async fn prune_reach(&self) -> Result<u64, ExposureError> {
        let mut tx = self.transaction().await?;
        sqlx::query(
            "WITH old AS MATERIALIZED (
               SELECT digest FROM public.flow_engine_pages
               WHERE reach_binding IS NOT NULL AND expires_ms<=floor(extract(epoch FROM now())*1000)::bigint
               ORDER BY expires_ms,digest LIMIT 512 FOR UPDATE SKIP LOCKED
             ) UPDATE public.flow_engine_pages p SET reach_binding=NULL
               FROM old WHERE p.digest=old.digest",
        )
        .execute(&mut *tx)
        .await?;
        let rows = sqlx::query(
            "WITH old AS MATERIALIZED (
               SELECT c.day_ms,c.scope,c.domain FROM public.flow_reach_coverage c
               WHERE c.day_ms < (SELECT GREATEST(valid_from_ms,
                 (floor(extract(epoch FROM now())/86400)::bigint+1-keep_days)*86400000)
                 FROM public.flow_reach_policy WHERE singleton)
               ORDER BY c.day_ms,c.scope,c.domain LIMIT 512 FOR UPDATE SKIP LOCKED
             ) DELETE FROM public.flow_reach_coverage c USING old o
               WHERE (c.day_ms,c.scope,c.domain)=(o.day_ms,o.scope,o.domain)",
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(rows.rows_affected())
    }
}
