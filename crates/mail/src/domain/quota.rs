//! MAIL-01f1: conservative initial budget for the shared outbound provider.
pub mod identity;

pub const DAILY_LIMIT: i64 = 200;
pub const TRANSACTIONAL_RESERVE: i64 = 50;
pub const REGISTRATION_RECIPIENT_DAILY: i64 = 3;
pub const REGISTRATION_IP_DAILY: i64 = 10;
pub const PASSWORD_RESET_RECIPIENT_DAILY: i64 = 3;
pub const PASSWORD_RESET_IP_DAILY: i64 = 10;
pub const OPERATOR_TEST_RECIPIENT_DAILY: i64 = 3;

/// Opaque keyed digests, not raw mailbox or IP. Construct only through
/// the versioned signer; do not deserialize from untrusted inputs.
/// Unknown signup/reset IPs share a restricted bucket for their purpose.
#[derive(Clone, Copy)]
pub struct QuotaKeys {
    recipient: [u8; 32],
    registration_ip: Option<[u8; 32]>,
    key_binding: [u8; 32],
    registration_intent: Option<tor_contracts::mail::MailIntent>,
    reset_intent: Option<tor_contracts::mail::MailIntent>,
    support: Option<SupportBinding>,
}

/// Exact support source and verified mailbox observation, never serialized.
#[derive(Clone, Copy)]
pub(crate) struct SupportBinding {
    pub(crate) intent: tor_contracts::mail::MailIntent,
    pub(crate) mailbox_revision: i64,
    pub(crate) address_sha256: [u8; 32],
    pub(crate) recipient_key: [u8; 32],
}

impl QuotaKeys {
    pub fn recipient(&self) -> &[u8; 32] {
        &self.recipient
    }

    pub fn registration_ip(&self) -> Option<&[u8; 32]> {
        self.registration_ip.as_ref()
    }

    pub(crate) fn key_binding(&self) -> &[u8; 32] {
        &self.key_binding
    }

    pub fn signup_source(&self) -> tor_contracts::mail::SignupMailSource {
        tor_contracts::mail::SignupMailSource {
            recipient_key: self.recipient,
            registration_ip_key: self.registration_ip,
            key_binding: self.key_binding,
        }
    }

    pub fn password_reset_source(&self) -> tor_contracts::mail::PasswordResetMailSource {
        tor_contracts::mail::PasswordResetMailSource {
            recipient_key: self.recipient,
            request_ip_key: self.registration_ip,
            key_binding: self.key_binding,
        }
    }

    pub(crate) fn matches_registration(&self, intent: tor_contracts::mail::MailIntent) -> bool {
        self.registration_intent == Some(intent)
    }

    pub(crate) fn matches_password_reset(&self, intent: tor_contracts::mail::MailIntent) -> bool {
        self.reset_intent == Some(intent)
    }

    pub(crate) fn support_binding(
        &self,
        intent: tor_contracts::mail::MailIntent,
    ) -> Option<SupportBinding> {
        self.support.filter(|value| {
            value.intent == intent
                && value.recipient_key == self.recipient
                && self.registration_ip.is_none()
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuotaDecision {
    /// Only a newly committed reservation authorizes a single SMTP attempt.
    Reserved,
    AlreadyReserved,
    StaleClaim,
    KeyMismatch,
    RegistrationEvidenceRequired,
    PasswordResetEvidenceRequired,
    DispatchNotAuthorized,
    RecipientSuppressed(super::suppression::SuppressionReason),
    CostStateUnavailable,
    CostEmergencyStop,
    CostNewsPaused,
    CostMonthlyLimit,
    CostMonthBoundary,
    GlobalDailyLimit,
    TransactionalReserve,
    GlobalPace,
    RegistrationRecipientDaily,
    RegistrationRecipientCooldown,
    RegistrationIpDaily,
    PasswordResetRecipientDaily,
    PasswordResetRecipientCooldown,
    PasswordResetIpDaily,
    OperatorTestDaily,
    OperatorTestCooldown,
}

impl QuotaDecision {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "reserved" => Some(Self::Reserved),
            "global_daily" => Some(Self::GlobalDailyLimit),
            "transactional_reserve" => Some(Self::TransactionalReserve),
            "global_pace" => Some(Self::GlobalPace),
            "recipient_daily" => Some(Self::RegistrationRecipientDaily),
            "recipient_cooldown" => Some(Self::RegistrationRecipientCooldown),
            "ip_daily" => Some(Self::RegistrationIpDaily),
            "reset_recipient_daily" => Some(Self::PasswordResetRecipientDaily),
            "reset_recipient_cooldown" => Some(Self::PasswordResetRecipientCooldown),
            "reset_ip_daily" => Some(Self::PasswordResetIpDaily),
            "operator_test_daily" => Some(Self::OperatorTestDaily),
            "operator_test_cooldown" => Some(Self::OperatorTestCooldown),
            "stale_claim" => Some(Self::StaleClaim),
            _ => None,
        }
    }
}
