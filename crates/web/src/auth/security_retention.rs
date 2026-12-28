use crate::worker_runtime::{
    maintenance::{changed, PREFERENCES, RETIREMENT, SECURITY},
    Outcome,
};
use tor_accounts::repositories::PgAccounts;
use tor_recommendations::repositories::{feedback::MaintenanceError, PgRecommendations};

/// Spawned explicitly by the server entry point, including AUTH=0 and REC=0.
pub async fn start(accounts: Option<PgAccounts>) -> Option<tokio::task::JoinHandle<()>> {
    let Some(accounts) = accounts else {
        for job in [SECURITY, PREFERENCES, RETIREMENT] {
            job.missing();
        }
        return None;
    };
    let store = PgRecommendations::new(accounts.pool().clone());
    Some(tokio::spawn(async move {
        // The three futures share cancellation, but never a timer or transaction.
        let preferences = store.maintenance();
        tokio::join!(
            SECURITY.run(&accounts, || async {
                accounts
                    .prune_security_batch()
                    .await
                    .map(changed)
                    .map_err(MaintenanceError::from)
            }),
            PREFERENCES.run(&accounts, || async {
                preferences.prune_preferences().await.map(changed)
            }),
            RETIREMENT.run(&accounts, || async {
                let (erased, pending) = preferences.retire_analytics_batch(256).await?;
                Ok(retirement_outcome(erased, pending))
            }),
        );
    }))
}

fn retirement_outcome(erased: u64, pending: bool) -> Outcome {
    match (erased, pending) {
        (0, true) => Outcome::Pending,
        (0, false) => Outcome::Idle,
        _ => Outcome::Progress,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_deletes_can_mean_a_busy_gate_or_normalization() {
        assert_eq!(retirement_outcome(0, true), Outcome::Pending);
        assert_eq!(retirement_outcome(0, false), Outcome::Idle);
        assert_eq!(retirement_outcome(256, true), Outcome::Progress);
        assert_eq!(retirement_outcome(1, false), Outcome::Progress);
    }
}
