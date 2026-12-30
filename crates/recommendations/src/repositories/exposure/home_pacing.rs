//! Bounded owner-side read of nonfinancial observations for trusted campaign
//! scopes. The homepage must not run a full report for every candidate.
use super::{report::limits, PgExposure};
use crate::domain::exposure::{ExposureError, MIN_OBSERVED_SAMPLE, MIN_OBSERVER_COVERAGE_PERCENT};
use sqlx::Row;
use std::{collections::BTreeSet, time::Duration};

const MAX_CAMPAIGNS: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HomeObservation {
    pub campaign_id: i64,
    pub book_id: i64,
    /// Qualified observed views for the full closed period, not paid impressions.
    /// Missing, withdrawn, unmeasured or incompletely measured means None.
    pub observed_views: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HomeObservationSnapshot {
    pub checked_at_epoch: i64,
    pub until_epoch: i64,
    pub healthy: bool,
    pub rows: Vec<HomeObservation>,
}

impl PgExposure {
    /// Trusted internal (campaign_id, book_id) pairs from the campaign owner.
    /// The aggregate has no revision dimension: consumers must not apply a
    /// revised target to counts from a different target/window. No HTTP access.
    pub async fn home_observation_snapshot(
        &self,
        campaigns: &[(i64, i64)],
    ) -> Result<HomeObservationSnapshot, ExposureError> {
        if campaigns.len() > MAX_CAMPAIGNS
            || campaigns
                .iter()
                .any(|&(campaign, book)| campaign <= 0 || book <= 0)
            || campaigns
                .iter()
                .map(|&(campaign, _)| campaign)
                .collect::<BTreeSet<_>>()
                .len()
                != campaigns.len()
        {
            return Err(ExposureError::Invalid);
        }
        tokio::time::timeout(
            Duration::from_millis(950),
            self.home_observation_snapshot_inner(campaigns),
        )
        .await
        .map_err(|_| ExposureError::Unavailable)?
    }

    async fn home_observation_snapshot_inner(
        &self,
        campaigns: &[(i64, i64)],
    ) -> Result<HomeObservationSnapshot, ExposureError> {
        let mut tx = self.pool.begin().await?;
        limits(&mut tx).await?;
        let (checked_at_epoch, until_epoch): (i64, i64) = sqlx::query_as(
            "SELECT floor(extract(epoch FROM now()))::bigint,
                    floor((extract(epoch FROM now())-900)/3600)::bigint*3600",
        )
        .fetch_one(&mut *tx)
        .await?;
        let health = self.read_source.health(&mut tx, 1, until_epoch).await?;
        let healthy = health.current.complete(1);
        let mut rows = Vec::with_capacity(campaigns.len());
        if healthy && !campaigns.is_empty() {
            let campaign_ids = campaigns.iter().map(|&(id, _)| id).collect::<Vec<_>>();
            let book_ids = campaigns.iter().map(|&(_, id)| id).collect::<Vec<_>>();
            let results = sqlx::query(self.read_source.sql(
                "SELECT scope.campaign_id,scope.book_id,
                        sum(h.opportunities)::bigint AS opportunities,
                        sum(h.rendered)::bigint AS rendered,
                        sum(h.views)::bigint AS views
                 FROM unnest($1::bigint[],$2::bigint[]) AS scope(campaign_id,book_id)
                 LEFT JOIN rec_materializable_books b ON b.id=scope.book_id
                 LEFT JOIN flow_observation_hourly h
                   ON h.book_id=b.id AND h.campaign_id=scope.campaign_id
                   AND h.surface='home' AND h.slot='home_promo_strip'
                   AND h.bucket>=to_timestamp(($3::bigint-86400)::double precision)
                   AND h.bucket<to_timestamp($3::bigint::double precision)
                 GROUP BY scope.campaign_id,scope.book_id
                 ORDER BY scope.campaign_id",
            ))
            .bind(campaign_ids)
            .bind(book_ids)
            .bind(until_epoch)
            .fetch_all(&mut *tx)
            .await?;
            for row in results {
                let opportunities: Option<i64> = row.try_get("opportunities")?;
                let rendered: Option<i64> = row.try_get("rendered")?;
                let views: Option<i64> = row.try_get("views")?;
                rows.push(HomeObservation {
                    campaign_id: row.try_get("campaign_id")?,
                    book_id: row.try_get("book_id")?,
                    observed_views: qualify(opportunities, rendered, views),
                });
            }
        } else {
            rows.extend(
                campaigns
                    .iter()
                    .map(|&(campaign_id, book_id)| HomeObservation {
                        campaign_id,
                        book_id,
                        observed_views: None,
                    }),
            );
            rows.sort_unstable_by_key(|row| row.campaign_id);
        }
        tx.commit().await?;
        Ok(HomeObservationSnapshot {
            checked_at_epoch,
            until_epoch,
            healthy,
            rows,
        })
    }
}

pub(super) fn qualify(
    opportunities: Option<i64>,
    rendered: Option<i64>,
    views: Option<i64>,
) -> Option<u64> {
    let (opportunities, rendered, views) = (opportunities?, rendered?, views?);
    if opportunities <= 0
        || rendered < MIN_OBSERVED_SAMPLE
        || rendered > opportunities
        || !(0..=rendered).contains(&views)
        || i128::from(rendered) * 100
            < i128::from(opportunities) * i128::from(MIN_OBSERVER_COVERAGE_PERCENT)
    {
        return None;
    }
    u64::try_from(views).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_inconsistent_counts_are_not_measured_zero() {
        for input in [
            (None, None, None),
            (Some(0), Some(0), Some(0)),
            (Some(25), Some(19), Some(0)),
            (Some(100), Some(79), Some(0)),
            (Some(25), Some(26), Some(0)),
            (Some(25), Some(20), Some(21)),
            (Some(25), Some(20), Some(-1)),
        ] {
            assert_eq!(qualify(input.0, input.1, input.2), None);
        }
        assert_eq!(qualify(Some(25), Some(20), Some(0)), Some(0));
        assert_eq!(qualify(Some(25), Some(20), Some(5)), Some(5));
        assert_eq!(qualify(Some(i64::MAX), Some(i64::MAX), Some(1)), Some(1));
    }
}
