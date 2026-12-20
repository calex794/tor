use super::*;
use crate::domain::html_health::{HtmlHealthPeriod, HtmlHealthReport};
impl PgHtmlHealth {
    pub async fn report(
        &self,
        days: i32,
        until_epoch: i64,
    ) -> Result<HtmlHealthReport, HtmlHealthError> {
        let mut tx = self.pool.begin().await?;
        limits(&mut tx, true).await?;
        let report = Self::read_in(&mut tx, days, until_epoch).await?;
        tx.commit().await?;
        Ok(report)
    }
    pub(crate) async fn read_in(
        tx: &mut Transaction<'_, Postgres>,
        days: i32,
        until_epoch: i64,
    ) -> Result<HtmlHealthReport, HtmlHealthError> {
        if !matches!(days, 1 | 7 | 30 | 90) || until_epoch <= 0 || until_epoch % 3600 != 0 {
            return Err(HtmlHealthError::Invalid);
        }
        let valid:bool=sqlx::query_scalar("SELECT $1<=extract(epoch FROM date_trunc('hour',now() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC')::bigint AND $1>=extract(epoch FROM now()-interval '3 hours')::bigint")
            .bind(until_epoch).fetch_one(&mut **tx).await?;
        if !valid {
            return Err(HtmlHealthError::Invalid);
        }
        // For each hour, the old per-worker proof is equivalent to coverage
        // by the union of acknowledged intervals and no overlap with any
        // unresolved tail. Build both unions once per report, not per hour.
        let rows=sqlx::query(r#"WITH bounds AS MATERIALIZED (
          SELECT ($2::bigint-$1::bigint*172800)*1000 AS from_ms,
                 ($2::bigint-$1::bigint*86400)*1000 AS current_ms,
                 $2::bigint*1000 AS until_ms,
                 (extract(epoch FROM date_trunc('hour',now() AT TIME ZONE 'UTC') AT TIME ZONE 'UTC')::bigint
                   - 180*86400::bigint)*1000 AS retention_ms
        ), hours AS (
          SELECT b,CASE WHEN b>=w.current_ms THEN 0 ELSE 1 END AS period,
                 w.retention_ms
          FROM bounds w CROSS JOIN LATERAL generate_series(w.from_ms,w.until_ms-3600000,3600000) b
        ), proof AS MATERIALIZED (
          SELECT coalesce(range_agg(int8range(e.started_ms,e.confirmed_ms,'[)')),'{}'::int8multirange) AS confirmed,
                 coalesce(range_agg(int8range(e.confirmed_ms,CASE WHEN e.retired THEN e.lease_until_ms ELSE NULL END,'[)')),'{}'::int8multirange) AS unresolved
          FROM ril_flow_health_epochs e CROSS JOIN bounds w
          WHERE int8range(e.started_ms,CASE WHEN e.retired THEN e.lease_until_ms ELSE NULL END,'[)')
                && int8range(w.from_ms,w.until_ms,'[)')
        ), flags AS MATERIALIZED (
          SELECT d.bucket_ms,bool_or(d.had_loss) AS loss,bool_or(d.had_error) AS error
          FROM ril_flow_health_hourly d CROSS JOIN bounds w
          WHERE d.bucket_ms>=w.from_ms AND d.bucket_ms<w.until_ms
          GROUP BY d.bucket_ms
        ), measured AS (
          SELECT h.period,
            p.confirmed @> int8range(h.b,h.b+3600000,'[)')
              AND NOT (p.unresolved && int8range(h.b,h.b+3600000,'[)'))
              AND h.b>=h.retention_ms AS covered,
            coalesce(d.loss,false) AS loss,coalesce(d.error,false) AS error
          FROM hours h CROSS JOIN proof p LEFT JOIN flags d ON d.bucket_ms=h.b
        ) SELECT period,count(*) FILTER(WHERE covered)::integer AS confirmed_hours,
          count(*) FILTER(WHERE loss)::integer AS loss_hours,count(*) FILTER(WHERE error)::integer AS error_hours
          FROM measured GROUP BY period ORDER BY period"#)
            .bind(days).bind(until_epoch).fetch_all(&mut **tx).await?;
        if rows.len() != 2 {
            return Err(HtmlHealthError::Unavailable);
        }
        let period = |row: &sqlx::postgres::PgRow| -> Result<HtmlHealthPeriod, HtmlHealthError> {
            Ok(HtmlHealthPeriod {
                confirmed_hours: row.try_get("confirmed_hours")?,
                loss_hours: row.try_get("loss_hours")?,
                error_hours: row.try_get("error_hours")?,
            })
        };
        Ok(HtmlHealthReport {
            until_epoch,
            current: period(&rows[0])?,
            previous: period(&rows[1])?,
        })
    }
}
