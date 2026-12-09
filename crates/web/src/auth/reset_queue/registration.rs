//! Registration ingress references and trusted source for the common worker.
//! No second runtime, SMTP connection, raw proof storage or browser-supplied recipient.
use tor_accounts::{
    repositories::PgAccounts,
    services::recipient_preflight::{RecipientDecision, RecipientPreflight},
};
use tor_contracts::mail::MailPurpose;
use tor_mail::{
    domain::{dispatch::DeferReason, quota::identity::QuotaKeySigner, MailClaim},
    repositories::PgMailQueue,
    services::dispatch::{ResolvedRegistration, SourceDecision},
};

fn enabled(capture: Option<&str>, dispatch: Option<&str>) -> bool {
    capture == Some("1") && dispatch == Some("1")
}

/// Capture is not itself permission to start dispatching registrations.
/// The existing server-owned runtime and operator activation remain required.
pub(super) fn selected() -> bool {
    enabled(
        std::env::var("TOR_MAIL_CAPTURE_REGISTRATION")
            .ok()
            .as_deref(),
        std::env::var("TOR_MAIL_REGISTRATION_DISPATCH_ENABLED")
            .ok()
            .as_deref(),
    )
}

fn remaining_registrations(pending: usize) -> Result<u32, ()> {
    let count = u32::try_from(pending).map_err(|_| ())?;
    100_u32.checked_sub(count).ok_or(())
}

pub(super) async fn handoff_once(accounts: &PgAccounts, queue: &PgMailQueue) -> Result<(), ()> {
    // Prioritize explicit user requests, without raising the existing
    // total batch size or starting a second task.
    let mut pending = accounts
        .pending_registration_resend_intents(100)
        .await
        .map_err(|_| ())?;
    let remaining = remaining_registrations(pending.len())?;
    pending.extend(
        accounts
            .pending_registration_mail_intents(remaining)
            .await
            .map_err(|_| ())?,
    );
    for intent in pending {
        let resend = intent.event_id.get() != intent.recipient.get();
        let resolved = if resend {
            let result = accounts.resolve_registration_resend(intent).await;
            result.map_err(|_| ())?
        } else {
            let result = accounts.resolve_registration_mail(intent).await;
            result.map_err(|_| ())?
        };
        if resolved.is_none() {
            continue;
        }
        // The committed unique reference is authoritative, even if a
        // previous process lost its acknowledgement after enqueue.
        queue.enqueue(intent).await.map_err(|_| ())?;
        if resend {
            accounts
                .mark_registration_resend_enqueued(intent)
                .await
                .map_err(|_| ())?;
        } else {
            accounts
                .mark_registration_mail_enqueued(intent)
                .await
                .map_err(|_| ())?;
        }
    }
    Ok(())
}

pub(super) async fn resolve(
    accounts: &PgAccounts,
    signer: &QuotaKeySigner,
    preflight: &RecipientPreflight,
    claim: MailClaim,
) -> SourceDecision {
    if claim.intent.purpose != MailPurpose::RegistrationConfirmation {
        return SourceDecision::Cancel;
    }
    let resolved = if claim.intent.event_id.get() == claim.intent.recipient.get() {
        accounts.resolve_registration_mail(claim.intent).await
    } else {
        accounts.resolve_registration_resend(claim.intent).await
    };
    let (candidate, evidence) = match resolved {
        Ok(Some(value)) => value,
        Ok(None) => return SourceDecision::Cancel,
        Err(_) => return SourceDecision::Unavailable,
    };
    let address = candidate.transport_address();
    let ready = match preflight.check(address).await {
        RecipientDecision::Ready(value) => value,
        RecipientDecision::Reject(_) => return SourceDecision::Cancel,
        RecipientDecision::Defer(_) => {
            return SourceDecision::Defer(DeferReason::DnsUnavailable);
        }
    };
    // Never let preflight silently rewrite the address used for signup
    // evidence or substitute an untrusted ingress IP.
    if ready.transport_address() != address {
        return SourceDecision::Cancel;
    }
    let Ok(keys) = signer.keys_for_registration(claim.intent, address, evidence) else {
        return SourceDecision::Unavailable;
    };
    match ResolvedRegistration::new(address.to_owned(), keys, candidate.revision()) {
        Some(source) => SourceDecision::RegistrationConfirmation(source),
        None => SourceDecision::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_handoff_never_wraps_or_exceeds_the_batch_cap() {
        assert_eq!(remaining_registrations(0), Ok(100));
        assert_eq!(remaining_registrations(99), Ok(1));
        assert_eq!(remaining_registrations(100), Ok(0));
        assert_eq!(remaining_registrations(101), Err(()));
        assert_eq!(remaining_registrations(usize::MAX), Err(()));
    }

    #[test]
    fn registration_capture_alone_never_selects_delivery() {
        for capture in [None, Some("0"), Some("1"), Some("invalid")] {
            for dispatch in [None, Some("0"), Some("1"), Some("invalid")] {
                assert_eq!(
                    enabled(capture, dispatch),
                    capture == Some("1") && dispatch == Some("1")
                );
            }
        }
    }
}
