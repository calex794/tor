//! Trusted source resolution and exact in-memory mailbox comparison.
use crate::domain::{
    dispatch::DeferReason,
    quota::{QuotaKeys, SupportBinding},
    MailClaim,
};
use std::{future::Future, pin::Pin};
use tor_contracts::mail::{MailIntent, MailPurpose};
use zeroize::Zeroizing;

/// Contains a private transport address, never logged, Debug or serialized.
pub struct ResolvedReset {
    pub(super) recipient: String,
    pub(super) keys: QuotaKeys,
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
    pub(super) revision: i64,
}

impl ResolvedRegistration {
    pub fn new(recipient: String, keys: QuotaKeys, mailbox_revision: i64) -> Option<Self> {
        (mailbox_revision > 0).then(|| Self {
            mailbox: ResolvedReset::new(recipient, keys),
            revision: mailbox_revision,
        })
    }
}

/// A support reply carries the exact typed source, not a login proof.
pub struct ResolvedSupport {
    mailbox: ResolvedReset,
    binding: SupportBinding,
}

impl ResolvedSupport {
    pub fn new(intent: MailIntent, recipient: String, keys: QuotaKeys) -> Option<Self> {
        Some(Self {
            mailbox: ResolvedReset::new(recipient, keys),
            binding: keys.support_binding(intent)?,
        })
    }

    fn same_source(&self, other: &Self) -> bool {
        self.binding.intent == other.binding.intent
            && self.binding.mailbox_revision == other.binding.mailbox_revision
            && self.binding.address_sha256 == other.binding.address_sha256
            && self.mailbox.same_source(&other.mailbox)
    }
}

pub enum SourceDecision {
    PasswordReset(ResolvedReset),
    RegistrationConfirmation(ResolvedRegistration),
    SupportReply(ResolvedSupport),
    Cancel,
    Defer(DeferReason),
    Unavailable,
}

pub type Resolve<'a> = Pin<Box<dyn Future<Output = SourceDecision> + Send + 'a>>;

/// Trusted account/service port. Never implemented from HTTP input or a
/// queue-stored address. The same source is resolved again after SMTP AUTH.
pub trait DispatchSource: Send + Sync {
    /// Existing reset-only sources cannot accidentally claim other purposes.
    fn purposes(&self) -> &'static [MailPurpose] {
        &[MailPurpose::PasswordReset]
    }

    fn resolve(&self, claim: MailClaim) -> Resolve<'_>;
    fn fresh_reset_proof(&self) -> Option<Zeroizing<String>>;

    fn fresh_registration_proof(&self) -> Option<Zeroizing<String>> {
        None
    }
}

pub(super) enum SourceRefusal {
    Cancel,
    Defer(DeferReason),
    Unavailable,
}

pub(super) enum ResolvedMail {
    Reset(ResolvedReset),
    Registration(ResolvedRegistration),
    Support(ResolvedSupport),
}

impl ResolvedMail {
    pub(super) fn from_decision(
        claim: MailClaim,
        decision: SourceDecision,
    ) -> Result<Self, SourceRefusal> {
        match (claim.intent.purpose, decision) {
            (MailPurpose::PasswordReset, SourceDecision::PasswordReset(value)) => {
                Ok(Self::Reset(value))
            }
            (
                MailPurpose::RegistrationConfirmation,
                SourceDecision::RegistrationConfirmation(value),
            ) => Ok(Self::Registration(value)),
            (MailPurpose::SupportReply, SourceDecision::SupportReply(value))
                if value.binding.intent == claim.intent =>
            {
                Ok(Self::Support(value))
            }
            (_, SourceDecision::Cancel) => Err(SourceRefusal::Cancel),
            (_, SourceDecision::Defer(reason)) => Err(SourceRefusal::Defer(reason)),
            _ => Err(SourceRefusal::Unavailable),
        }
    }

    pub(super) fn mailbox(&self) -> &ResolvedReset {
        match self {
            Self::Reset(value) => value,
            Self::Registration(value) => &value.mailbox,
            Self::Support(value) => &value.mailbox,
        }
    }

    pub(super) fn same_source(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Reset(a), Self::Reset(b)) => a.same_source(b),
            (Self::Registration(a), Self::Registration(b)) => {
                a.revision == b.revision && a.mailbox.same_source(&b.mailbox)
            }
            (Self::Support(a), Self::Support(b)) => a.same_source(b),
            _ => false,
        }
    }
}
