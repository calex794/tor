//! Staged reset request ingress and durable reference handoff; no email I/O.
use crate::worker_runtime::{self, Outcome, Worker};
use std::{ffi::OsStr, net::IpAddr, sync::Arc, time::Duration};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tor_accounts::{domain::email::delivery_address, repositories::PgAccounts};
use tor_mail::{domain::quota::identity::QuotaKeySigner, repositories::PgMailQueue};
use zeroize::Zeroizing;

mod dispatch;
mod registration;
mod support_reply;
pub use dispatch::build_password_reset_dispatch;
#[cfg(all(test, feature = "test-mail-loopback"))]
pub(crate) use dispatch::{deliver_registration_resend, exercise_support_worker};

const DATABASE_BUDGET: Duration = Duration::from_secs(3);

/// First result suppresses the legacy MTA; second admits durable ingress.
/// The managed worker is the single production switch when BOTH old
/// ingress selectors are absent. Explicit legacy values keep their old
/// semantics, including queue-only isolated tests and the local test MTA.
fn queue_selection(
    reset: Option<&OsStr>,
    queue: Option<&OsStr>,
    worker: Option<&OsStr>,
) -> (bool, bool) {
    let one = Some(OsStr::new("1"));
    if reset.is_none() && queue.is_none() {
        return (worker.is_some_and(|value| value != "0"), worker == one);
    }
    (
        queue.is_some_and(|value| value != "0"),
        reset == one && queue == one,
    )
}

fn queue_selection_from_env() -> (bool, bool) {
    queue_selection(
        std::env::var_os("TOR_PASSWORD_RESET_ENABLED").as_deref(),
        std::env::var_os("TOR_PASSWORD_RESET_QUEUE_ENABLED").as_deref(),
        std::env::var_os("TOR_MAIL_DISPATCH_WORKER_ENABLED").as_deref(),
    )
}

/// Even malformed nonzero selections suppress the legacy path.
pub(super) fn queue_selected() -> bool {
    queue_selection_from_env().0
}

/// Shared exact ingress/worker configuration. Neither path logs the key.
pub(crate) fn configured_signer() -> Option<Arc<QuotaKeySigner>> {
    if !queue_selection_from_env().1 {
        return None;
    }
    let key = Zeroizing::new(std::env::var("TOR_MAIL_QUOTA_KEY").ok()?);
    Some(Arc::new(QuotaKeySigner::from_hex(key.as_str())?))
}

#[derive(Clone)]
pub(super) struct ResetQueue {
    signer: Arc<QuotaKeySigner>,
    permits: Arc<Semaphore>,
}

impl ResetQueue {
    pub(super) fn from_env() -> Option<Self> {
        Some(Self {
            signer: configured_signer()?,
            permits: Arc::new(Semaphore::new(4)),
        })
    }

    pub(super) fn reserve(&self) -> Option<OwnedSemaphorePermit> {
        self.permits.clone().try_acquire_owned().ok()
    }

    pub(super) async fn capture(
        &self,
        accounts: PgAccounts,
        email: String,
        verified_ip: Option<IpAddr>,
        _permit: OwnedSemaphorePermit,
    ) {
        let Ok(address) = delivery_address(&email) else {
            return;
        };
        let Ok(keys) = self.signer.keys(&address, verified_ip) else {
            return;
        };
        // Do not distinguish a missing account, throttled source or successful
        // source in the HTTP response, or log identifiers on failures.
        if !matches!(
            tokio::time::timeout(
                DATABASE_BUDGET,
                accounts.capture_password_reset_mail_request(&email, keys.password_reset_source()),
            )
            .await,
            Ok(Ok(_))
        ) {
            eprintln!("TOR_RESET_SOURCE_UNAVAILABLE");
        }
    }
}

async fn handoff_once(accounts: &PgAccounts, queue: &PgMailQueue) -> Result<(), ()> {
    let pending = accounts
        .pending_password_reset_mail_intents(100)
        .await
        .map_err(|_| ())?;
    for intent in pending {
        // The worker still must re-resolve the source after claim and
        // immediately before proof issuance. This is only a durable reference.
        if accounts
            .resolve_password_reset_mail_request(intent)
            .await
            .map_err(|_| ())?
            .is_none()
        {
            continue;
        }
        // Both Ok(true) and Ok(false) prove the unique reference exists;
        // errors/timeouts do not acknowledge the source.
        queue.enqueue(intent).await.map_err(|_| ())?;
        accounts
            .mark_password_reset_mail_enqueued(intent)
            .await
            .map_err(|_| ())?;
    }
    Ok(())
}

/// Explicit server-entry-point task; no worker is created by Router construction.
/// No transport, quota reservation, proof issuance or automatic retry of SMTP.
pub fn start_handoff(accounts: Option<PgAccounts>) -> Option<tokio::task::JoinHandle<()>> {
    if std::env::var("TOR_AUTH_ENABLED").as_deref() != Ok("1") {
        worker_runtime::record_startup(Worker::MailHandoff, false, false, false);
        return None;
    }
    let Some(accounts) = accounts else {
        worker_runtime::record_startup(Worker::MailHandoff, false, false, false);
        return None;
    };
    if ResetQueue::from_env().is_none() {
        let (suppressed, selected) = queue_selection_from_env();
        let requested = suppressed || selected;
        worker_runtime::record_startup(Worker::MailHandoff, !requested, requested, false);
        return None;
    }
    let queue = PgMailQueue::new(accounts.pool().clone());
    let registration_enabled = registration::selected();
    let support_enabled = support_reply::selected();
    let support = tor_support::repositories::postgres::PgSupport::new(accounts.pool().clone());
    worker_runtime::started(Worker::MailHandoff);
    Some(tokio::spawn(async move {
        let mut timer = tokio::time::interval(Duration::from_secs(5));
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            timer.tick().await;
            let cycle = worker_runtime::cycle(Worker::MailHandoff);
            let mut outcome = Outcome::from_check(
                tokio::time::timeout(DATABASE_BUDGET, handoff_once(&accounts, &queue)).await,
            );
            if outcome != Outcome::Pending {
                eprintln!("TOR_RESET_HANDOFF_UNAVAILABLE");
            }
            if registration_enabled {
                let observed = Outcome::from_check(
                    tokio::time::timeout(
                        DATABASE_BUDGET,
                        registration::handoff_once(&accounts, &queue),
                    )
                    .await,
                );
                if observed != Outcome::Pending {
                    eprintln!("TOR_REGISTRATION_MAIL_HANDOFF_UNAVAILABLE");
                }
                outcome = outcome.merge(observed);
            }
            if support_enabled {
                let observed = Outcome::from_check(
                    tokio::time::timeout(
                        DATABASE_BUDGET,
                        support_reply::handoff_once(&support, &queue),
                    )
                    .await,
                );
                if observed != Outcome::Pending {
                    eprintln!("TOR_SUPPORT_MAIL_HANDOFF_UNAVAILABLE");
                }
                outcome = outcome.merge(observed);
            }
            cycle.finish(outcome);
        }
    }))
}

#[cfg(test)]
mod selection_tests {
    use super::*;

    #[test]
    fn managed_mail_single_switch_and_legacy_selection_are_exhaustive() {
        let options = [None, Some("0"), Some("1"), Some("invalid")];
        for reset in options {
            for queue in options {
                for worker in options {
                    let actual = queue_selection(
                        reset.map(OsStr::new),
                        queue.map(OsStr::new),
                        worker.map(OsStr::new),
                    );
                    let expected = if reset.is_none() && queue.is_none() {
                        (matches!(worker, Some("1" | "invalid")), worker == Some("1"))
                    } else {
                        (
                            matches!(queue, Some("1" | "invalid")),
                            reset == Some("1") && queue == Some("1"),
                        )
                    };
                    assert_eq!(actual, expected, "{reset:?}/{queue:?}/{worker:?}");
                }
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn invalid_non_utf8_worker_cannot_select_legacy_delivery() {
        use std::os::unix::ffi::OsStrExt;
        assert_eq!(
            queue_selection(None, None, Some(OsStr::from_bytes(b"\xff"))),
            (true, false)
        );
    }
}
