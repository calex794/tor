//! One explicitly configured server-owned mail runtime. A new process is
//! always stopped, including when a restored database says enabled.
use crate::auth::reset_queue::{build_password_reset_dispatch, configured_signer};
use std::{future::Future, sync::Arc, time::Duration};
use tokio::{sync::watch, task::JoinHandle};
use tor_accounts::{
    domain::email::{delivery_address, disposable::DisposableMode},
    repositories::PgAccounts,
    services::{recipient_dns::MailDnsResolver, recipient_preflight::RecipientPreflight},
};
use tor_mail::{
    domain::{launch::LaunchSnapshot, postbox_profile::ProfileMasterKey},
    repositories::launch::{DispatchDelivery, PgMailLaunch},
    services::{
        launch::{LaunchError, LaunchFence},
        operator_test::{OperatorTestResult, OperatorTestSender},
        postbox::ResetOrigin,
    },
};
use zeroize::Zeroizing;

// DispatchWorker bounds an entire attempt at 90 seconds. Do not equate
// timeout or forced abortion with a durable send acknowledgement.
const DRAIN_LIMIT: Duration = Duration::from_secs(95);

#[derive(Clone)]
pub(crate) struct MailControl {
    fence: Arc<LaunchFence>,
    test: Option<Arc<TestRuntime>>,
}

struct TestRuntime {
    recipient: String,
    sender: OperatorTestSender,
}

impl MailControl {
    pub(crate) fn fence(&self) -> &LaunchFence {
        &self.fence
    }

    pub(crate) fn test_recipient(&self) -> Option<&str> {
        self.test.as_ref().map(|test| test.recipient.as_str())
    }

    pub(crate) fn delivery_proof<'a>(&'a self, code: &'a str) -> Option<DispatchDelivery<'a>> {
        self.test
            .as_ref()
            .map(|test| test.sender.delivery_proof(code))
    }

    /// The HTTP request owns this bounded operation; no detached sender or
    /// replay queue. HTTP graceful drain covers it, and shutdown retires
    /// the same fence before another SMTP submission can begin.
    pub(crate) async fn run_operator_test(
        &self,
        snapshot: &LaunchSnapshot,
        actor: i64,
        session: &[u8; 32],
    ) -> OperatorTestResult {
        let Some(test) = &self.test else {
            return OperatorTestResult::NotSent;
        };
        let Ok(grant) = self.fence.authorize_operator_test(snapshot, actor, session) else {
            return OperatorTestResult::NotSent;
        };
        test.sender.run(grant).await
    }

    pub(crate) fn stop(&self) -> Result<(), LaunchError> {
        self.fence.stop()
    }
}

#[derive(Clone)]
pub(super) struct StopHandle {
    control: MailControl,
    signal: watch::Sender<bool>,
}

impl StopHandle {
    pub(super) fn request_stop(&self) {
        if self.control.fence.retire().is_err() {
            tracing::warn!("System mail launch authority unavailable at shutdown");
        }
        self.signal.send_replace(true);
    }
}

pub(super) struct ManagedMail {
    stop: StopHandle,
    task: Option<JoinHandle<()>>,
}

impl ManagedMail {
    pub(super) fn from_env(accounts: Option<&PgAccounts>) -> Result<Option<Self>, &'static str> {
        let selected = match std::env::var("TOR_MAIL_DISPATCH_WORKER_ENABLED") {
            Ok(value) if value == "1" => true,
            Ok(value) if value == "0" => false,
            Err(std::env::VarError::NotPresent) => false,
            _ => return Err("invalid TOR_MAIL_DISPATCH_WORKER_ENABLED"),
        };
        if !selected {
            return Ok(None);
        }
        if std::env::var("TOR_AUTH_ENABLED").as_deref() != Ok("1") {
            return Err("mail worker requires authenticated PostgreSQL runtime");
        }
        let accounts = accounts.ok_or("mail worker requires PostgreSQL")?;
        let signer = configured_signer().ok_or("mail worker reset configuration unavailable")?;
        let origin = std::env::var("TOR_PUBLIC_ORIGIN").map_err(|_| "mail origin unavailable")?;
        let origin = ResetOrigin::new(&origin).ok_or("mail worker requires HTTPS origin")?;
        let master = Arc::new(profile_master_key()?);
        let preflight = Arc::new(RecipientPreflight::new(
            system_dns()?,
            DisposableMode::Observe,
        ));
        let fence = Arc::new(LaunchFence::new());
        let test = match std::env::var("TOR_MAIL_OPERATOR_TEST_RECIPIENT") {
            Ok(value) => {
                let recipient = validate_test_recipient(value)?;
                let sender = OperatorTestSender::new(
                    PgMailLaunch::new(accounts.pool().clone()),
                    fence.clone(),
                    master.clone(),
                    signer.clone(),
                    recipient.clone(),
                );
                Some(Arc::new(TestRuntime { recipient, sender }))
            }
            Err(std::env::VarError::NotPresent) => None,
            _ => return Err("invalid TOR_MAIL_OPERATOR_TEST_RECIPIENT"),
        };
        let worker = build_password_reset_dispatch(
            accounts.clone(),
            signer,
            preflight,
            fence.clone(),
            master,
            origin,
        );
        // No DB observation, queue claim, DNS lookup or connection until
        // the same fresh process fence has been explicitly armed.
        Ok(Some(Self::spawn(fence, test, move |shutdown| async move {
            worker.run(shutdown).await;
        })))
    }

    fn spawn<F, Fut>(fence: Arc<LaunchFence>, test: Option<Arc<TestRuntime>>, run: F) -> Self
    where
        F: FnOnce(watch::Receiver<bool>) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let (signal, receiver) = watch::channel(false);
        Self {
            stop: StopHandle {
                control: MailControl { fence, test },
                signal,
            },
            task: Some(tokio::spawn(run(receiver))),
        }
    }

    pub(super) fn control(&self) -> MailControl {
        self.stop.control.clone()
    }

    pub(super) fn stop_handle(&self) -> StopHandle {
        self.stop.clone()
    }

    pub(super) async fn drain(mut self) -> bool {
        self.stop.request_stop();
        let Some(mut task) = self.task.take() else {
            return false;
        };
        let drained = tokio::time::timeout(DRAIN_LIMIT, &mut task).await;
        match drained {
            Ok(Ok(())) => true,
            _ => {
                task.abort();
                let _ = task.await;
                false
            }
        }
    }
}

impl Drop for ManagedMail {
    fn drop(&mut self) {
        self.stop.request_stop();
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

/// A configured address must be the exact canonical account spelling and
/// a valid ASCII transport mailbox. This does not verify mailbox ownership.
fn validate_test_recipient(value: String) -> Result<String, &'static str> {
    if !value.is_ascii()
        || value.to_ascii_lowercase() != value
        || delivery_address(&value).ok().as_deref() != Some(value.as_str())
    {
        return Err("invalid TOR_MAIL_OPERATOR_TEST_RECIPIENT");
    }
    Ok(value)
}

pub(crate) fn profile_master_key() -> Result<ProfileMasterKey, &'static str> {
    let unavailable = "Postbox profile master key unavailable";
    let version = std::env::var("TOR_POSTBOX_PROFILE_KEY_VERSION")
        .map_err(|_| unavailable)?
        .parse::<i32>()
        .map_err(|_| unavailable)?;
    let encoded =
        Zeroizing::new(std::env::var("TOR_POSTBOX_PROFILE_MASTER_KEY").map_err(|_| unavailable)?);
    ProfileMasterKey::from_base64(version, &encoded).map_err(|_| unavailable)
}

#[cfg(any(unix, target_os = "windows"))]
fn system_dns() -> Result<Arc<dyn MailDnsResolver>, &'static str> {
    use tor_accounts::repositories::recipient_dns::SystemMailDns;
    Ok(Arc::new(SystemMailDns::from_system()?))
}

#[cfg(not(any(unix, target_os = "windows")))]
fn system_dns() -> Result<Arc<dyn MailDnsResolver>, &'static str> {
    Err("system mail DNS unsupported")
}

#[cfg(test)]
mod tests;
