//! HOME-05D1: qualified organic home exposure for bounded internal book scopes.
//! Not a popularity ranking, visibility grant, or user-level impression history.
use super::{home_pacing::qualify, read_source::ReadSource, report::limits, PgExposure};
use crate::domain::exposure::{ExposureError, LOW_CONFIRMED_VIEWS};
use sqlx::{Postgres, Row, Transaction};
use std::{collections::BTreeSet, time::Duration};

mod cache;
mod underexposed;
pub use cache::HomeDiscoveryCache;

pub(in crate::repositories) const MAX_HOME_DISCOVERY_BOOKS: usize = 512;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HomeDiscoveryObservation {
    pub book_id: i64,
    pub observed_views: Option<u64>,
}

impl HomeDiscoveryObservation {
    /// Unknown observations never qualify as confirmed low exposure.
    pub fn is_underexposed(&self) -> bool {
        self.observed_views
            .is_some_and(|views| i128::from(views) < i128::from(LOW_CONFIRMED_VIEWS))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HomeDiscoverySnapshot {
    pub checked_at_epoch: i64,
    pub until_epoch: i64,
    pub healthy: bool,
    pub rows: Vec<HomeDiscoveryObservation>,
}

impl PgExposure {
    /// Internal evidence for unique candidate IDs, with a closed 24-hour
    /// window and the same durable health/coverage checks as campaign pacing.
    /// The caller still owes live reader ACL and discovery exclusions.
    /// Do not call separately for each card or use as a public report.
    pub async fn home_discovery_snapshot(
        &self,
        book_ids: &[i64],
    ) -> Result<HomeDiscoverySnapshot, ExposureError> {
        if book_ids.len() > MAX_HOME_DISCOVERY_BOOKS
            || book_ids.iter().any(|&id| id <= 0)
            || book_ids.iter().collect::<BTreeSet<_>>().len() != book_ids.len()
        {
            return Err(ExposureError::Invalid);
        }
        tokio::time::timeout(
            Duration::from_millis(950),
            self.home_discovery_snapshot_inner(book_ids),
        )
        .await
        .map_err(|_| ExposureError::Unavailable)?
    }

    async fn home_discovery_snapshot_inner(
        &self,
        book_ids: &[i64],
    ) -> Result<HomeDiscoverySnapshot, ExposureError> {
        let mut tx = self.pool.begin().await?;
        limits(&mut tx).await?;
        let (checked_at_epoch, until_epoch, healthy) =
            observation_window(&mut tx, self.read_source).await?;
        let mut rows = Vec::with_capacity(book_ids.len());
        if healthy && !book_ids.is_empty() {
            let results = sqlx::query(self.read_source.sql(
                "SELECT scope.book_id,counts.opportunities,counts.rendered,counts.views
                 FROM unnest($1::bigint[]) AS scope(book_id)
                 LEFT JOIN rec_materializable_books b ON b.id=scope.book_id
                 LEFT JOIN LATERAL (
                   SELECT sum(h.opportunities)::bigint AS opportunities,
                          sum(h.rendered)::bigint AS rendered,
                          sum(h.views)::bigint AS views
                   FROM flow_observation_hourly h
                   WHERE h.book_id=b.id AND h.surface='home'
                     AND h.campaign_id=0 AND h.slot=''
                     AND h.bucket>=to_timestamp(($2::bigint-86400)::double precision)
                     AND h.bucket<to_timestamp($2::bigint::double precision)
                 ) counts ON true
                 ORDER BY scope.book_id",
            ))
            .bind(book_ids)
            .bind(until_epoch)
            .fetch_all(&mut *tx)
            .await?;
            for row in results {
                rows.push(HomeDiscoveryObservation {
                    book_id: row.try_get("book_id")?,
                    observed_views: qualify(
                        row.try_get("opportunities")?,
                        row.try_get("rendered")?,
                        row.try_get("views")?,
                    ),
                });
            }
        } else {
            rows.extend(book_ids.iter().map(|&book_id| HomeDiscoveryObservation {
                book_id,
                observed_views: None,
            }));
            rows.sort_unstable_by_key(|row| row.book_id);
        }
        tx.commit().await?;
        Ok(HomeDiscoverySnapshot {
            checked_at_epoch,
            until_epoch,
            healthy,
            rows,
        })
    }
}

async fn observation_window(
    tx: &mut Transaction<'_, Postgres>,
    source: ReadSource,
) -> Result<(i64, i64, bool), ExposureError> {
    let (checked_at_epoch, until_epoch): (i64, i64) = sqlx::query_as(
        "SELECT floor(extract(epoch FROM now()))::bigint,
                floor((extract(epoch FROM now())-900)/3600)::bigint*3600",
    )
    .fetch_one(&mut **tx)
    .await?;
    let health = source.health(tx, 1, until_epoch).await?;
    Ok((checked_at_epoch, until_epoch, health.current.complete(1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_low_exposure_is_eligible() {
        for (observed_views, expected) in [
            (None, false),
            (Some(0), true),
            (Some(4), true),
            (Some(5), false),
            (Some(u64::MAX), false),
        ] {
            let row = HomeDiscoveryObservation {
                book_id: 1,
                observed_views,
            };
            assert_eq!(row.is_underexposed(), expected);
        }
    }
}
