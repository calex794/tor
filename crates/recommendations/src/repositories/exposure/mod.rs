//! Anonymous aggregate owner. Short-lived nonce state is unrelated to retired REC subjects.
use crate::domain::exposure::*;
use sqlx::{PgPool, Row};
use std::str::FromStr;
use tor_contracts::exposure::{
    CardObservation, EditorialPlacement, ExposureSurface, PromotionSlot,
};
mod engine;
pub use engine::{
    AccountReachReport, BookReadingReport, DiscoveryCohortCounts, DiscoveryCohortRow,
    DiscoveryHour, DurationCounts, DurationFilter, DurationItem, DurationReport, DurationView,
    EngineReceipt, PgFlowEngine, ReadingCatalogueSnapshot, ReadingPresence, ReadingSessionDay,
    ReadingSessionReport, RegistrationProbe, ShadowCohortSummary, ShadowHourComparison,
};
mod health;
pub use health::PgExposureHealth;
mod home_discovery;
pub(super) use home_discovery::MAX_HOME_DISCOVERY_BOOKS;
pub use home_discovery::{HomeDiscoveryCache, HomeDiscoveryObservation, HomeDiscoverySnapshot};
mod home_pacing;
pub use home_pacing::{HomeObservation, HomeObservationSnapshot};
mod read_source;
mod readiness;
mod report;
mod signal_summary;
mod write;

#[derive(Clone)]
pub struct PgExposure {
    pool: PgPool,
    read_source: read_source::ReadSource,
}
impl PgExposure {
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            read_source: read_source::ReadSource::Legacy,
        }
    }

    /// Explicit read selection. Never unions overlapping shadow history.
    #[must_use]
    pub fn with_compact_reads(mut self, enabled: bool) -> Self {
        self.read_source = if enabled {
            read_source::ReadSource::Compact
        } else {
            read_source::ReadSource::Legacy
        };
        self
    }

    pub fn compact_reads(&self) -> bool {
        self.read_source == read_source::ReadSource::Compact
    }
}
// Diagnostic output is enabled only on disposable CI. SQLSTATE is the
// five-character PostgreSQL classification, never an error message or SQL.
fn log_sqlstate(operation: &'static str, error: &sqlx::Error) {
    if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
        || std::env::var("TOR_FLOW_SCALE_DIAGNOSTIC_LOG").as_deref() != Ok("1")
    {
        return;
    }
    let code = error
        .as_database_error()
        .and_then(|database| database.code());
    let code = code
        .as_deref()
        .filter(|value| {
            value.len() == 5
                && value
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
        })
        .unwrap_or("none");
    eprintln!("FLOW_EXPOSURE_SQL_FAILURE operation={operation} sqlstate={code}");
}
impl From<sqlx::Error> for ExposureError {
    fn from(error: sqlx::Error) -> Self {
        log_sqlstate("conversion", &error);
        Self::Unavailable
    }
}
// Only callers that have not written or committed a transaction may use
// this classification. Never turn a connection/commit error into a retry.
fn prewrite_lock_error(error: sqlx::Error) -> ExposureError {
    log_sqlstate("prewrite_lock", &error);
    if error
        .as_database_error()
        .and_then(|database| database.code())
        .as_deref()
        == Some("55P03")
    {
        ExposureError::Contended
    } else {
        ExposureError::Unavailable
    }
}
fn card(row: &sqlx::postgres::PgRow) -> Result<CardObservation, ExposureError> {
    let surface = ExposureSurface::from_str(row.try_get("surface")?)
        .map_err(|_| ExposureError::Unavailable)?;
    let campaign_id: i64 = row.try_get("campaign_id")?;
    Ok(CardObservation {
        book_id: row.try_get("book_id")?,
        surface,
        editorial: if campaign_id == 0 {
            None
        } else {
            Some(EditorialPlacement {
                campaign_id,
                revision: row.try_get("campaign_revision")?,
                slot: PromotionSlot::from_str(row.try_get("slot")?)
                    .map_err(|_| ExposureError::Unavailable)?,
            })
        },
    })
}
fn counts(row: &sqlx::postgres::PgRow, prefix: &str) -> Result<Counts, ExposureError> {
    Ok(Counts {
        opportunities: row.try_get(format!("{prefix}opportunities").as_str())?,
        rendered: row.try_get(format!("{prefix}rendered").as_str())?,
        views: row.try_get(format!("{prefix}views").as_str())?,
        clicks: row.try_get(format!("{prefix}clicks").as_str())?,
        expired_unobserved: row.try_get(format!("{prefix}expired_unobserved").as_str())?,
        replayed: row.try_get(format!("{prefix}replayed").as_str())?,
    })
}
