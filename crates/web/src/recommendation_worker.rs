//! Only the versioned metadata/manual builder. Retired analytics consumers stay absent.
mod returns;
pub use returns::{book_reading_returns_enabled, reading_returns_enabled};
use crate::worker_runtime::{maintenance::CONTEXTUAL, Outcome};
use tor_accounts::repositories::PgAccounts;
use tor_recommendations::repositories::PgRecommendations;

/// Called once by the process entry point, never while constructing an HTTP router.
/// An administrator must explicitly create a building generation; idle work is read-only.
pub fn start_contextual(accounts: Option<PgAccounts>) -> Option<tokio::task::JoinHandle<()>> {
    let Some(accounts) = accounts else {
        CONTEXTUAL.missing();
        return None;
    };
    let store = PgRecommendations::new(accounts.pool().clone());
    Some(tokio::spawn(async move {
        let builder = store.maintenance();
        CONTEXTUAL
            .run(&accounts, || async {
                if builder.advance_contextual_generation().await? {
                    Ok(Outcome::Progress)
                } else {
                    Ok(Outcome::Idle)
                }
            })
            .await;
    }))
}
