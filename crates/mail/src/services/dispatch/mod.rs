//! One outbound dispatcher. Product handlers resolve trusted source events;
//! they never send email or reserve provider capacity themselves.
use crate::{
    domain::{
        dispatch::{DeferDecision, DeferReason},
        launch::RegistrationCompletion,
        postbox_profile::ProfileMasterKey,
        quota::QuotaKeys,
        MailClaim, MailOutcome,
    },
    repositories::{
        dispatch::DispatchStores, launch::PgMailLaunch, postbox_feedback::PgPostboxFeedback,
        quota::PgMailQuota, PgMailQueue,
    },
    services::{
        launch::{LaunchFence, LaunchScope},
        postbox::{ConnectFailure, PostboxCredentials, PostboxTransport, ResetOrigin},
    },
};
use sha2::{Digest, Sha256};
use std::{future::Future, pin::Pin, sync::Arc, time::Duration};
use tokio::{sync::watch, time::timeout};
use tor_contracts::mail::MailPurpose;
use zeroize::Zeroizing;

mod policy;
use policy::{quota_action, QuotaAction};

const STEP_LIMIT: Duration = Duration::from_secs(90);
const TICK: Duration = Duration::from_secs(1);

/// Contains a private transport address, never logged, Debug or serialized.
pub struct ResolvedReset {
    recipient: String,
    keys: QuotaKeys,
}

impl ResolvedReset {
    pub fn new(recipient: String, keys: QuotaKeys) -> Self {
        Self { recipient, keys }
    }

    fn same_source(&self, other: &Self) -> bool {
        self.recipient == other.recipient
            && self.keys.recipient() == other.keys.recipient()
            && self.keys.registration_ip() == other.keys.registration_ip()
            && self.keys.key_binding() == other.keys.key_binding()
    }
}

/// Exact registration mailbox and original, non-reused account revision.
pub struct ResolvedRegistration {
    mailbox: ResolvedReset,
    revision: i64,
}

impl ResolvedRegistration {
    pub fn new(recipient: String, keys: QuotaKeys, mailbox_revision: i64) -> Option<Self> {
        (mailbox_revision > 0).then(|| Self {
            mailbox: ResolvedReset::new(recipient, keys),
            revision: mailbox_revision,
        })
    }
}

pub enum SourceDecision {
    PasswordReset(ResolvedReset),
    RegistrationConfirmation(ResolvedRegistration),
    Cancel,
    Defer(DeferReason),
    Unavailable,
}

pub type Resolve<'a> = Pin<Box<dyn Future<Output = SourceDecision> + Send + 'a>>;

/// Trusted account/service port. Never implemented from HTTP input or a
/// queue-stored address. The same source is resolved again after SMTP AUTH.
pub trait DispatchSource: Send + Sync {
    /// Existing reset-only sources cannot accidentally claim registration.
    fn purposes(&self) -> &'static [MailPurpose] {
        &[MailPurpose::PasswordReset]
    }

    fn resolve(&self, claim: MailClaim) -> Resolve<'_>;
    fn fresh_reset_proof(&self) -> Option<Zeroizing<String>>;

    fn fresh_registration_proof(&self) -> Option<Zeroizing<String>> {
        None
    }
}

enum SourceRefusal {
    Cancel,
    Defer(DeferReason),
    Unavailable,
}

enum ResolvedMail {
    Reset(ResolvedReset),
    Registration(ResolvedRegistration),
}

impl ResolvedMail {
    fn from_decision(claim: MailClaim, decision: SourceDecision) -> Result<Self, SourceRefusal> {
        match (claim.intent.purpose, decision) {
            (MailPurpose::PasswordReset, SourceDecision::PasswordReset(value)) => {
                Ok(Self::Reset(value))
            }
            (
                MailPurpose::RegistrationConfirmation,
                SourceDecision::RegistrationConfirmation(value),
            ) => Ok(Self::Registration(value)),
            (_, SourceDecision::Cancel) => Err(SourceRefusal::Cancel),
            (_, SourceDecision::Defer(reason)) => Err(SourceRefusal::Defer(reason)),
            _ => Err(SourceRefusal::Unavailable),
        }
    }

    fn mailbox(&self) -> &ResolvedReset {
        match self {
            Self::Reset(value) => value,
            Self::Registration(value) => &value.mailbox,
        }
    }

    fn same_source(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Reset(a), Self::Reset(b)) => a.same_source(b),
            (Self::Registration(a), Self::Registration(b)) => {
                a.revision == b.revision && a.mailbox.same_source(&b.mailbox)
            }
            _ => false,
        }
    }
}

enum Completion {
    Reset([u8; 32]),
    Registration(RegistrationCompletion),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkerStep {
    Stopped,
    Busy,
    Idle,
    Deferred,
    Terminal(MailOutcome),
    Unavailable,
}

/// Construct explicitly with the shared launch authority and reviewed
/// configuration. Constructing it performs no queries, DNS or SMTP.
pub struct DispatchWorker {
    fence: Arc<LaunchFence>,
    source: Arc<dyn DispatchSource>,
    master: Arc<ProfileMasterKey>,
    origin: ResetOrigin,
    queue: PgMailQueue,
    launch: PgMailLaunch,
    quota: PgMailQuota,
    feedback: PgPostboxFeedback,
}

impl DispatchWorker {
    pub fn new(
        stores: DispatchStores,
        fence: Arc<LaunchFence>,
        source: Arc<dyn DispatchSource>,
        master: Arc<ProfileMasterKey>,
        origin: ResetOrigin,
    ) -> Self {
        Self {
            fence,
            source,
            master,
            origin,
            queue: stores.queue,
            launch: stores.launch,
            quota: stores.quota,
            feedback: stores.feedback,
        }
    }

    /// Explicit runtime task entry point. The caller must share this fence
    /// with the future operator activation/stop handlers. Shutdown drains
    /// the current bounded attempt, not an arbitrary number of queued jobs.
    pub async fn run(&self, mut shutdown: watch::Receiver<bool>) {
        let mut timer = tokio::time::interval(TICK);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            if *shutdown.borrow() {
                break;
            }
            tokio::select! {
                biased;
                result = shutdown.changed() => {
                    if result.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
                _ = timer.tick() => {
                    let _ = self.step().await;
                }
            }
        }
        let _ = self.fence.retire();
    }

    /// One bounded, serialized attempt. An error/timeout can mean a committed
    /// reservation or a delivered message, so stop rather than replay.
    pub async fn step(&self) -> WorkerStep {
        // A stopped or test-only fence must not compete for the sender lock.
        // Repeat under the lock because activation can change concurrently.
        if !self.fence.dispatch_armed() {
            return WorkerStep::Stopped;
        }
        let Some(_serial) = self.fence.try_dispatch_worker() else {
            return WorkerStep::Busy;
        };
        if !self.fence.dispatch_armed() {
            return WorkerStep::Stopped;
        }
        match timeout(STEP_LIMIT, self.step_inner()).await {
            Ok(Ok(result)) => result,
            _ => {
                let _ = self.fence.stop();
                WorkerStep::Unavailable
            }
        }
    }

    async fn step_inner(&self) -> Result<WorkerStep, ()> {
        let Some(snapshot) = self.launch.snapshot().await.map_err(|_| ())? else {
            self.fence.stop().map_err(|_| ())?;
            return Ok(WorkerStep::Stopped);
        };
        if self
            .fence
            .permit_reservation(&snapshot, LaunchScope::Dispatch)
            .is_err()
        {
            return Ok(WorkerStep::Stopped);
        }
        self.queue.recover_expired().await.map_err(|_| ())?;
        // Only installed and explicitly selected sources can claim work.
        let Some(claim) = self
            .queue
            .claim_next_for(self.source.purposes())
            .await
            .map_err(|_| ())?
        else {
            return Ok(WorkerStep::Idle);
        };
        let first = match ResolvedMail::from_decision(claim, self.source.resolve(claim).await) {
            Ok(value) => value,
            Err(decision) => return self.source_denied(claim, decision).await,
        };
        let Ok(grant) = self.fence.authorize_dispatch(&snapshot, claim) else {
            return self.defer(claim, DeferReason::ActivationUnavailable).await;
        };
        let Some(profile) = self.launch.dispatch_profile(&grant).await.map_err(|_| ())? else {
            self.fence.stop().map_err(|_| ())?;
            return self.defer(claim, DeferReason::ActivationUnavailable).await;
        };
        let identity = profile.identity().identity_id();
        let transport = PostboxTransport::new(profile.identity().sender()).map_err(|_| ())?;
        let secrets = self.master.open(&profile).map_err(|_| ())?;
        let credentials =
            PostboxCredentials::new(secrets.access().to_owned(), secrets.secret().to_owned())
                .map_err(|_| ())?;
        drop(secrets);
        // AUTH can be slow, but never submits a message or charges mail quota.
        if !self.fence.dispatch_armed() {
            return self.defer(claim, DeferReason::ActivationUnavailable).await;
        }
        let connection = match transport.connect(&credentials).await {
            Ok(connection) => connection,
            Err(ConnectFailure::Unavailable) => {
                return self.defer(claim, DeferReason::TransportUnavailable).await;
            }
            Err(ConnectFailure::AuthenticationRejected) => {
                self.fence.stop().map_err(|_| ())?;
                return self.defer(claim, DeferReason::ActivationUnavailable).await;
            }
        };
        drop(credentials);
        let current = match ResolvedMail::from_decision(claim, self.source.resolve(claim).await) {
            Ok(value) => value,
            Err(decision) => return self.source_denied(claim, decision).await,
        };
        if !first.same_source(&current) {
            return self.finish(claim, MailOutcome::Cancelled).await;
        }
        if !self.fence.dispatch_armed() {
            return self.defer(claim, DeferReason::ActivationUnavailable).await;
        }
        let reservation = self
            .quota
            .reserve_dispatch(&grant, current.mailbox().keys)
            .await
            .map_err(|_| ())?;
        match quota_action(reservation) {
            QuotaAction::Proceed => {}
            QuotaAction::Defer(reason) => return self.defer(claim, reason).await,
            QuotaAction::Cancel => return self.finish(claim, MailOutcome::Cancelled).await,
            QuotaAction::Stop => {
                self.fence.stop().map_err(|_| ())?;
                return self.defer(claim, DeferReason::ActivationUnavailable).await;
            }
            QuotaAction::Quarantine => return Err(()),
        }

        // From here no retry is legal. A failure before consume_start also
        // leaves a charged counter not consumed by the process approval.
        let token = match &current {
            ResolvedMail::Reset(_) => self.source.fresh_reset_proof(),
            ResolvedMail::Registration(_) => self.source.fresh_registration_proof(),
        };
        let Some(token) = token else {
            self.fence.stop().map_err(|_| ())?;
            return self.finish(claim, MailOutcome::Failed).await;
        };
        let digest: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        let mailbox = current.mailbox();
        let prepared = match &current {
            ResolvedMail::Reset(_) => {
                self.feedback
                    .prepare_password_reset_dispatch(&grant, identity, &digest, mailbox.keys)
                    .await
            }
            ResolvedMail::Registration(value) => {
                self.feedback
                    .prepare_registration_dispatch(
                        &grant,
                        identity,
                        &digest,
                        value.revision,
                        mailbox.keys,
                    )
                    .await
            }
        };
        let Some(prepared) = prepared.map_err(|_| ())? else {
            self.fence.stop().map_err(|_| ())?;
            return self.finish(claim, MailOutcome::Cancelled).await;
        };
        let (completion, message) = match &current {
            ResolvedMail::Reset(_) => (
                Completion::Reset(digest),
                transport.prepare_reset_message(
                    &self.origin,
                    &mailbox.recipient,
                    token.as_str(),
                    prepared.marker(),
                ),
            ),
            ResolvedMail::Registration(_) => (
                Completion::Registration(prepared.registration_completion().ok_or(())?),
                transport.prepare_registration_message(
                    &self.origin,
                    &mailbox.recipient,
                    token.as_str(),
                    prepared.marker(),
                ),
            ),
        };
        drop(token);
        let Ok(message) = message else {
            return self.abort_prepared(claim, identity, &completion).await;
        };
        let Some(start) = self.launch.dispatch_start(prepared).await.map_err(|_| ())? else {
            return self.abort_prepared(claim, identity, &completion).await;
        };
        if self.fence.consume_dispatch_start(start).is_err() {
            return self.abort_prepared(claim, identity, &completion).await;
        }
        // No intervening await before starting the single-use SMTPS session.
        let submission = connection.submit(message).await;
        let outcome = submission.terminal_outcome();
        self.finish_prepared(
            claim,
            identity,
            &completion,
            outcome,
            submission.accepted_id(),
        )
        .await?;
        if outcome == MailOutcome::Uncertain {
            // The provider may have accepted it. Do not retry; require
            // operator review before starting a new unrelated message.
            self.fence.stop().map_err(|_| ())?;
        }
        Ok(WorkerStep::Terminal(outcome))
    }

    async fn source_denied(
        &self,
        claim: MailClaim,
        decision: SourceRefusal,
    ) -> Result<WorkerStep, ()> {
        match decision {
            SourceRefusal::Cancel => self.finish(claim, MailOutcome::Cancelled).await,
            SourceRefusal::Defer(reason) => self.defer(claim, reason).await,
            SourceRefusal::Unavailable => Err(()),
        }
    }

    async fn defer(&self, claim: MailClaim, reason: DeferReason) -> Result<WorkerStep, ()> {
        match self
            .queue
            .defer_unreserved(claim, reason)
            .await
            .map_err(|_| ())?
        {
            DeferDecision::Deferred => Ok(WorkerStep::Deferred),
            DeferDecision::Exhausted => Ok(WorkerStep::Terminal(MailOutcome::Failed)),
            DeferDecision::Charged | DeferDecision::Stale => Err(()),
        }
    }

    async fn finish(&self, claim: MailClaim, outcome: MailOutcome) -> Result<WorkerStep, ()> {
        if self.queue.finish(claim, outcome).await.map_err(|_| ())? {
            Ok(WorkerStep::Terminal(outcome))
        } else {
            Err(())
        }
    }

    async fn finish_prepared(
        &self,
        claim: MailClaim,
        identity: &str,
        completion: &Completion,
        outcome: MailOutcome,
        provider_id: Option<&str>,
    ) -> Result<WorkerStep, ()> {
        let finished = match completion {
            Completion::Reset(digest) => {
                self.feedback
                    .finish_password_reset(claim, identity, digest, outcome, provider_id)
                    .await
            }
            Completion::Registration(reference) => {
                self.feedback
                    .finish_registration(reference, identity, outcome, provider_id)
                    .await
            }
        };
        if finished.map_err(|_| ())? {
            Ok(WorkerStep::Terminal(outcome))
        } else {
            Err(())
        }
    }

    async fn abort_prepared(
        &self,
        claim: MailClaim,
        identity: &str,
        completion: &Completion,
    ) -> Result<WorkerStep, ()> {
        self.fence.stop().map_err(|_| ())?;
        self.finish_prepared(claim, identity, completion, MailOutcome::Cancelled, None)
            .await
    }
}

#[cfg(test)]
mod tests;
