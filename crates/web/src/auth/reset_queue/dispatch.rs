//! Account-owned resolver for the common outbound dispatcher.
//! The site passes one shared preflight cache and launch fence; no new
//! independent SMTP worker is created here.
use super::PgAccounts;
use std::sync::Arc;
use tor_accounts::services::{
    recipient_preflight::{RecipientDecision, RecipientPreflight},
    security::generate_session_token,
};
use tor_contracts::mail::MailPurpose;
use tor_mail::{
    domain::{
        dispatch::DeferReason, postbox_profile::ProfileMasterKey, quota::identity::QuotaKeySigner,
        MailClaim,
    },
    repositories::dispatch::DispatchStores,
    services::{
        dispatch::{DispatchSource, DispatchWorker, Resolve, ResolvedReset, SourceDecision},
        launch::LaunchFence,
        postbox::ResetOrigin,
    },
};
use tor_support::repositories::postgres::PgSupport;
use zeroize::Zeroizing;

struct ResetSource {
    accounts: PgAccounts,
    signer: Arc<QuotaKeySigner>,
    preflight: Arc<RecipientPreflight>,
    registration_enabled: bool,
    support_enabled: bool,
    support: PgSupport,
}

impl DispatchSource for ResetSource {
    fn purposes(&self) -> &'static [MailPurpose] {
        selected_purposes(self.registration_enabled, self.support_enabled)
    }

    fn resolve(&self, claim: MailClaim) -> Resolve<'_> {
        Box::pin(async move {
            if claim.intent.purpose == MailPurpose::RegistrationConfirmation
                && self.registration_enabled
            {
                return super::registration::resolve(
                    &self.accounts,
                    &self.signer,
                    &self.preflight,
                    claim,
                )
                .await;
            }
            if claim.intent.purpose == MailPurpose::SupportReply && self.support_enabled {
                return super::support_reply::resolve(
                    &self.accounts,
                    &self.support,
                    &self.signer,
                    &self.preflight,
                    claim,
                )
                .await;
            }
            if claim.intent.purpose != MailPurpose::PasswordReset {
                return SourceDecision::Cancel;
            }
            let (evidence, address) = match self
                .accounts
                .resolve_password_reset_mail_request(claim.intent)
                .await
            {
                Ok(Some(value)) => value,
                Ok(None) => return SourceDecision::Cancel,
                Err(_) => return SourceDecision::Unavailable,
            };
            let ready = match self.preflight.check(&address).await {
                RecipientDecision::Ready(value) => value,
                RecipientDecision::Reject(_) => return SourceDecision::Cancel,
                RecipientDecision::Defer(_) => {
                    return SourceDecision::Defer(DeferReason::DnsUnavailable);
                }
            };
            let transport_address = ready.transport_address();
            let Ok(keys) =
                self.signer
                    .keys_for_password_reset(claim.intent, transport_address, evidence)
            else {
                // A changed/missing key or mismatched source cannot authorize
                // delivery. The worker must stop for operator review.
                return SourceDecision::Unavailable;
            };
            SourceDecision::PasswordReset(ResolvedReset::new(transport_address.to_owned(), keys))
        })
    }

    fn fresh_reset_proof(&self) -> Option<Zeroizing<String>> {
        Some(Zeroizing::new(generate_session_token()))
    }

    fn fresh_registration_proof(&self) -> Option<Zeroizing<String>> {
        self.registration_enabled
            .then(|| Zeroizing::new(generate_session_token()))
    }
}

fn selected_purposes(registration: bool, support: bool) -> &'static [MailPurpose] {
    use MailPurpose::*;
    match (registration, support) {
        (false, false) => &[PasswordReset],
        (true, false) => &[PasswordReset, RegistrationConfirmation],
        (false, true) => &[PasswordReset, SupportReply],
        (true, true) => &[PasswordReset, RegistrationConfirmation, SupportReply],
    }
}

/// Composition seam for the single server-owned mail runtime.
/// Constructing this does not start a task or contact Postbox.
pub fn build_password_reset_dispatch(
    accounts: PgAccounts,
    signer: Arc<QuotaKeySigner>,
    preflight: Arc<RecipientPreflight>,
    fence: Arc<LaunchFence>,
    master: Arc<ProfileMasterKey>,
    origin: ResetOrigin,
) -> DispatchWorker {
    let pool = accounts.pool().clone();
    let source = Arc::new(ResetSource {
        support: PgSupport::new(pool.clone()),
        accounts,
        signer,
        preflight,
        registration_enabled: super::registration::selected(),
        support_enabled: super::support_reply::selected(),
    });
    DispatchWorker::new(DispatchStores::new(pool), fence, source, master, origin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicitly_selected_product_sources_are_claimable() {
        use MailPurpose::*;
        assert_eq!(selected_purposes(false, false), &[PasswordReset]);
        assert_eq!(
            selected_purposes(true, false),
            &[PasswordReset, RegistrationConfirmation]
        );
        assert_eq!(
            selected_purposes(false, true),
            &[PasswordReset, SupportReply]
        );
        assert_eq!(
            selected_purposes(true, true),
            &[PasswordReset, RegistrationConfirmation, SupportReply]
        );
        for registration in [false, true] {
            for support in [false, true] {
                assert!(!selected_purposes(registration, support).contains(&ProjectNews));
            }
        }
    }
}

#[cfg(all(test, feature = "test-mail-loopback"))]
mod support_acceptance;
#[cfg(all(test, feature = "test-mail-loopback"))]
pub(crate) use support_acceptance::exercise_support_worker;

#[cfg(all(test, feature = "test-mail-loopback"))]
mod registration_acceptance;
#[cfg(all(test, feature = "test-mail-loopback"))]
pub(crate) use registration_acceptance::deliver_registration_resend;
