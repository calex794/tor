//! One read authority per snapshot. Only fixed internal SQL templates enter
//! this adapter; request values continue to use bound parameters.
use super::PgExposureHealth;
use crate::domain::{exposure::ExposureError, exposure_health::ExposureHealth};
use sqlx::{Postgres, Transaction};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ReadSource {
    Legacy,
    Compact,
}

impl ReadSource {
    pub(super) fn sql(self, template: &str) -> sqlx::AssertSqlSafe<String> {
        if self == Self::Legacy {
            return sqlx::AssertSqlSafe(template.to_owned());
        }
        // Keep the millisecond index column bare, converting only the bounds.
        // Fixed templates all use h as the hourly aggregate alias.
        let mut sql = template
            .replace("flow_observation_hourly", "flow_engine_hourly")
            .replace("h.replayed", "h.duplicate_bits")
            .replace(
                "a.until-make_interval(hours=>$1*48)",
                "(extract(epoch FROM (a.until-make_interval(hours=>$1*48)))::bigint*1000)",
            )
            .replace(
                "a.until-make_interval(hours=>$1*24)",
                "(extract(epoch FROM (a.until-make_interval(hours=>$1*24)))::bigint*1000)",
            )
            .replace(
                "h.bucket<a.until",
                "h.bucket<(extract(epoch FROM a.until)::bigint*1000)",
            )
            .replace("h.bucket", "h.bucket_ms");
        for parameter in ["$1", "$2", "$3"] {
            sql = sql.replace(
                &format!("to_timestamp(({parameter}::bigint-86400)::double precision)"),
                &format!("(({parameter}::bigint-86400)*1000)"),
            );
            sql = sql.replace(
                &format!("to_timestamp({parameter}::bigint::double precision)"),
                &format!("({parameter}::bigint*1000)"),
            );
        }
        sqlx::AssertSqlSafe(sql)
    }

    pub(super) async fn health(
        self,
        tx: &mut Transaction<'_, Postgres>,
        days: i32,
        until_epoch: i64,
    ) -> Result<ExposureHealth, ExposureError> {
        if self == Self::Legacy {
            return PgExposureHealth::report_in(tx, days, until_epoch).await;
        }
        // The shared lease currently fences writes but only certifies the old
        // per-card queue. Do not borrow its historic coverage for compact.
        // Positive descriptive counts remain available; policies requiring
        // complete windows must remain unknown until compact health is proven.
        Ok(ExposureHealth {
            until_epoch,
            current: Default::default(),
            previous: Default::default(),
        })
    }
}
