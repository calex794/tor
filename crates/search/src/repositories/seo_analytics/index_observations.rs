//! Daily reservation before provider I/O; no retry of uncertain external work.
use super::*;
use crate::repositories::{PgSearch, SearchError};

impl PgSeoAnalytics {
    pub async fn claim_index_observation(&self, source: &Source) -> Result<Option<IndexClaim>, E> {
        source.key.validate()?;
        let mut tx = self.pool.begin().await.map_err(|_| E::Unavailable)?;
        limits(&mut tx, false).await?;
        let admitted: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM flow_seo_sources
             WHERE id=$1 AND provider=$2 AND property=$3 AND origin=$4 AND enabled FOR SHARE",
        )
        .bind(source.id)
        .bind(source.key.provider.key())
        .bind(&source.key.property)
        .bind(&source.key.origin)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| E::Unavailable)?;
        if admitted.is_none() {
            return Err(E::Stale);
        }
        sqlx::query(
            "DELETE FROM flow_seo_index_observations WHERE (provider,day) IN (
                SELECT provider,day FROM flow_seo_index_observations
                WHERE day<(now() AT TIME ZONE 'UTC')::date-31
                ORDER BY day LIMIT 32 FOR UPDATE SKIP LOCKED)",
        )
        .execute(&mut *tx)
        .await
        .map_err(|_| E::Unavailable)?;
        let row: Option<(String, String)> = sqlx::query_as(
            "INSERT INTO flow_seo_index_observations(provider,day,source_id)
             VALUES($1,(now() AT TIME ZONE 'UTC')::date,$2)
             ON CONFLICT(provider,day) DO NOTHING RETURNING day::text,(day-7)::text",
        )
        .bind(source.key.provider.key())
        .bind(source.id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| E::Unavailable)?;
        tx.commit().await.map_err(|_| E::Unavailable)?;
        Ok(row.map(|(day, from)| IndexClaim {
            source: source.clone(),
            day,
            from,
        }))
    }

    pub async fn finish_index_observation(
        &self,
        claim: &IndexClaim,
        result: Result<Option<IndexObservation>, E>,
    ) -> Result<(), E> {
        let source = &claim.source;
        source.key.validate()?;
        if !valid_day(&claim.day) || !valid_day(&claim.from) {
            return Err(E::Invalid);
        }
        let (state, observation, error) = match result {
            Ok(Some(value)) if value.valid(source.key.provider, &claim.from, &claim.day) => (
                "available",
                Some(serde_json::to_string(&value).map_err(|_| E::InvalidResponse)?),
                None,
            ),
            Ok(Some(_)) => return Err(E::InvalidResponse),
            Ok(None) => ("no_data", None, None),
            Err(error) => ("error", None, Some(error.code())),
        };
        let mut tx = self.pool.begin().await.map_err(|_| E::Unavailable)?;
        limits(&mut tx, false).await?;
        let admitted: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM flow_seo_sources
             WHERE id=$1 AND provider=$2 AND property=$3 AND origin=$4 AND enabled FOR SHARE",
        )
        .bind(source.id)
        .bind(source.key.provider.key())
        .bind(&source.key.property)
        .bind(&source.key.origin)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| E::Unavailable)?;
        if admitted.is_none() {
            return Err(E::Stale);
        }
        let changed = sqlx::query(
            "UPDATE flow_seo_index_observations SET state=$4,observation=$5::text::jsonb,
                 last_error=$6,finished_at=clock_timestamp()
             WHERE provider=$1 AND day=$2::text::date AND source_id=$3 AND state='running'
               AND started_at>clock_timestamp()-interval '180 seconds'
               AND day=(now() AT TIME ZONE 'UTC')::date",
        )
        .bind(source.key.provider.key())
        .bind(&claim.day)
        .bind(source.id)
        .bind(state)
        .bind(observation)
        .bind(error)
        .execute(&mut *tx)
        .await
        .map_err(|_| E::Unavailable)?;
        if changed.rows_affected() != 1 {
            return Err(E::Stale);
        }
        tx.commit().await.map_err(|_| E::Unavailable)
    }
}

#[derive(sqlx::FromRow)]
struct Stored {
    origin: String,
    day: String,
    from_day: String,
    measured: String,
    age_seconds: i64,
    state: String,
    last_error: Option<String>,
    observation: Option<String>,
}

impl PgSearch {
    /// At most the latest attempt and two available observations, only for
    /// the current enabled FLOW property. No request-time provider access.
    pub async fn seo_index_observations(
        &self,
        provider: Provider,
    ) -> Result<Vec<IndexRecord>, SearchError> {
        if self.viewer_digest.is_some() {
            return Err(SearchError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| SearchError::Unavailable)?;
        limits(&mut tx, true)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        let rows: Vec<Stored> = sqlx::query_as(
            "WITH current_source AS MATERIALIZED (
                 SELECT id,origin FROM flow_seo_sources WHERE provider=$1 AND enabled
             ), picked AS (
                 (SELECT o.day FROM flow_seo_index_observations o JOIN current_source s ON s.id=o.source_id
                  WHERE o.provider=$1 ORDER BY o.day DESC LIMIT 1)
                 UNION
                 (SELECT o.day FROM flow_seo_index_observations o JOIN current_source s ON s.id=o.source_id
                  WHERE o.provider=$1 AND o.state='available' ORDER BY o.day DESC LIMIT 2)
             )
             SELECT s.origin,o.day::text AS day,(o.day-7)::text AS from_day,
                    to_char(coalesce(o.finished_at,o.started_at) AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI') AS measured,
                    floor(extract(epoch FROM now()-coalesce(o.finished_at,o.started_at)))::bigint AS age_seconds,
                    CASE WHEN o.state='running' AND o.started_at<now()-interval '180 seconds'
                         THEN 'interrupted' ELSE o.state END AS state,
                    o.last_error,o.observation::text AS observation
             FROM picked JOIN flow_seo_index_observations o USING(day)
             JOIN current_source s ON s.id=o.source_id WHERE o.provider=$1
             ORDER BY o.day DESC",
        ).bind(provider.key()).fetch_all(&mut *tx).await.map_err(|_| SearchError::Unavailable)?;
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        rows.into_iter()
            .map(|r| {
                let observation = r
                    .observation
                    .as_deref()
                    .map(serde_json::from_str::<IndexObservation>)
                    .transpose()
                    .map_err(|_| SearchError::Unavailable)?;
                if observation
                    .as_ref()
                    .is_some_and(|v| !v.valid(provider, &r.from_day, &r.day))
                    || (r.state == "available") != observation.is_some()
                {
                    return Err(SearchError::Unavailable);
                }
                Ok(IndexRecord {
                    origin: r.origin,
                    day: r.day,
                    measured: r.measured,
                    state: r.state,
                    age_seconds: r.age_seconds,
                    last_error: r.last_error,
                    observation,
                })
            })
            .collect()
    }
}
