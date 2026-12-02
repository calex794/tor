//! Trusted support reply handoff and source resolution. No SMTP or proof minting.
use tor_accounts::{
    repositories::PgAccounts,
    services::recipient_preflight::{RecipientDecision, RecipientPreflight},
};
use tor_contracts::mail::MailPurpose;
use tor_mail::{
    domain::{dispatch::DeferReason, quota::identity::QuotaKeySigner, MailClaim},
    repositories::PgMailQueue,
    services::dispatch::{ResolvedSupport, SourceDecision},
};
use tor_support::repositories::postgres::PgSupport;

fn enabled(worker: Option<&str>, dispatch: Option<&str>) -> bool {
    worker == Some("1") && dispatch == Some("1")
}

/// Independently selected, default-off product source. The existing managed
/// worker, account runtime and fresh operator activation are still required.
pub(super) fn selected() -> bool {
    enabled(
        std::env::var("TOR_MAIL_DISPATCH_WORKER_ENABLED")
            .ok()
            .as_deref(),
        std::env::var("TOR_MAIL_SUPPORT_DISPATCH_ENABLED")
            .ok()
            .as_deref(),
    )
}

pub(super) async fn handoff_once(support: &PgSupport, queue: &PgMailQueue) -> Result<(), ()> {
    let pending = support.pending_mail_replies(100).await.map_err(|_| ())?;
    for intent in pending {
        if support
            .mail_reply_revision(intent)
            .await
            .map_err(|_| ())?
            .is_none()
        {
            continue;
        }
        // Both results prove the unique reference exists. An error never
        // acknowledges the original support event.
        queue.enqueue(intent).await.map_err(|_| ())?;
        support
            .mark_mail_reply_enqueued(intent)
            .await
            .map_err(|_| ())?;
    }
    Ok(())
}

pub(super) async fn resolve(
    accounts: &PgAccounts,
    support: &PgSupport,
    signer: &QuotaKeySigner,
    preflight: &RecipientPreflight,
    claim: MailClaim,
) -> SourceDecision {
    if claim.intent.purpose != MailPurpose::SupportReply {
        return SourceDecision::Cancel;
    }
    let revision = match support.mail_reply_revision(claim.intent).await {
        Ok(Some(value)) => value,
        Ok(None) => return SourceDecision::Cancel,
        Err(_) => return SourceDecision::Unavailable,
    };
    let candidate = match accounts
        .verified_mailbox_candidate(claim.intent.recipient, revision)
        .await
    {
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
    if ready.transport_address() != address {
        return SourceDecision::Cancel;
    }
    let Ok(keys) = signer.keys_for_support_reply(
        claim.intent,
        address,
        candidate.revision(),
        *candidate.address_digest(),
    ) else {
        return SourceDecision::Unavailable;
    };
    match ResolvedSupport::new(claim.intent, address.to_owned(), keys) {
        Some(source) => SourceDecision::SupportReply(source),
        None => SourceDecision::Unavailable,
    }
}

#[cfg(test)]
mod tests;
#[cfg(all(test, feature = "test-mail-loopback"))]
pub(super) use tests::{pg, FixtureDns};
