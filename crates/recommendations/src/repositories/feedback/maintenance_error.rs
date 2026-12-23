//! Closed diagnostic vocabulary. Never forward database messages or query text.
use super::FeedbackError;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MaintenanceError {
    PoolTimeout,
    PoolClosed,
    LockTimeout,
    QueryCanceled,
    Database,
    Invalid,
    InvalidResult,
}

impl From<sqlx::Error> for MaintenanceError {
    fn from(error: sqlx::Error) -> Self {
        match error {
            sqlx::Error::PoolTimedOut => Self::PoolTimeout,
            sqlx::Error::PoolClosed => Self::PoolClosed,
            sqlx::Error::Database(db) => match db.code().as_deref() {
                Some("55P03") => Self::LockTimeout,
                Some("57014") => Self::QueryCanceled,
                _ => Self::Database,
            },
            _ => Self::Database,
        }
    }
}

impl From<MaintenanceError> for FeedbackError {
    fn from(error: MaintenanceError) -> Self {
        match error {
            MaintenanceError::Invalid => Self::Invalid,
            _ => Self::Unavailable,
        }
    }
}
