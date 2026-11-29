//! MOD-OPS-ALERT-01 / #661: internal detection ONLY, not notification delivery.
//! A failed or stopped worker cannot destroy observations already in PostgreSQL.
use std::time::Duration;
use tor_accounts::repositories::PgAccounts;
use tor_web::worker_runtime::{self, Outcome, Worker};

const PERIOD: Duration = Duration::from_secs(60);
const BATCH_LIMIT: u16 = 250;

/// Default-on only in an authenticated PostgreSQL runtime. An explicit stop
/// remains available; malformed settings and impossible explicit starts fail.
pub(crate) fn worker_opt_in(
    flag: Option<&str>,
    demo: bool,
    has_database: bool,
    has_auth: bool,
) -> Result<bool, &'static str> {
    match flag {
        None => Ok(!demo && has_database && has_auth),
        Some("0") => Ok(false),
        Some("1") if !demo && has_database && has_auth => Ok(true),
        Some("1") => Err("MOD overdue observation requires authenticated PostgreSQL (not demo)"),
        _ => Err("TOR_MOD_OVERDUE_OBSERVER_ENABLED must be 0 or 1"),
    }
}

/// An automatic worker is optional when its additive schema is unavailable.
/// Explicit operator activation or dependent delivery must still fail startup.
pub(crate) fn schema_ready(available: bool, required: bool) -> Result<bool, &'static str> {
    match (available, required) {
        (true, _) => Ok(true),
        (false, false) => Ok(false),
        (false, true) => Err("MOD overdue observation ledger migration is not applied"),
    }
}

/// Runs only after HTTP listener binding and a successful schema probe.
/// Repeated scan attempts are safe across process restarts and multiple
/// replicas because the repository uses a PostgreSQL transaction advisory
/// lock and immutable source/threshold uniqueness.
///
/// This worker never calls the social notification consumer, mail provider,
/// push endpoint, or the user-facing notification outbox.
pub(crate) fn start(accounts: PgAccounts) -> tokio::task::JoinHandle<()> {
    worker_runtime::started(Worker::Moderation);
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(PERIOD);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            timer.tick().await;
            let cycle = worker_runtime::cycle(Worker::Moderation);
            let outcome = match accounts
                .scan_moderation_overdue_observations(BATCH_LIMIT)
                .await
            {
                Ok(result) if result.opened > 0 || result.resolved > 0 => {
                    tracing::info!(
                        opened = result.opened,
                        resolved = result.resolved,
                        "MOD overdue observations reconciled (no delivery)"
                    );
                    Outcome::Progress
                }
                Ok(_) => Outcome::Idle,
                Err(error) => {
                    tracing::warn!(
                        ?error,
                        "MOD overdue observation scan failed; will retry next tick"
                    );
                    Outcome::Failure
                }
            };
            cycle.finish(outcome);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::{schema_ready, worker_opt_in};

    #[test]
    fn automatic_observation_requires_authenticated_postgresql() {
        for demo in [false, true] {
            for database in [false, true] {
                for auth in [false, true] {
                    let ready = !demo && database && auth;
                    assert_eq!(worker_opt_in(None, demo, database, auth), Ok(ready));
                    assert_eq!(worker_opt_in(Some("0"), demo, database, auth), Ok(false));
                    assert_eq!(
                        worker_opt_in(Some("1"), demo, database, auth).is_ok(),
                        ready
                    );
                }
            }
        }
    }

    #[test]
    fn automatic_missing_schema_skips_but_required_schema_fails_closed() {
        assert_eq!(schema_ready(true, false), Ok(true));
        assert_eq!(schema_ready(true, true), Ok(true));
        assert_eq!(schema_ready(false, false), Ok(false));
        assert!(schema_ready(false, true).is_err());
    }

    #[test]
    fn invalid_configuration_never_starts_observer() {
        for flag in ["", "yes", "true", "on", "2", " 1"] {
            assert!(worker_opt_in(Some(flag), false, true, true).is_err());
        }
        for (demo, database, auth) in [
            (true, true, true),
            (false, false, true),
            (false, true, false),
            (true, false, false),
        ] {
            assert!(worker_opt_in(Some("1"), demo, database, auth).is_err());
        }
    }
}
