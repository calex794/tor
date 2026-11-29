use super::*;
use crate::domain::quota::QuotaDecision;
use tor_contracts::mail::MailPurpose;
use zeroize::Zeroizing;

struct NeverResolve;

impl DispatchSource for NeverResolve {
    fn resolve(&self, _: MailClaim) -> Resolve<'_> {
        panic!("stopped worker must never resolve a source");
    }

    fn fresh_reset_proof(&self) -> Option<Zeroizing<String>> {
        panic!("stopped worker must never mint a proof");
    }
}

#[tokio::test]
async fn stopped_test_only_and_busy_workers_do_not_even_connect_to_the_database() {
    use base64::{engine::general_purpose::STANDARD, Engine};

    // Lazy pool: no TCP connection unless a query is actually attempted.
    let stores = DispatchStores::lazy_fixture();
    let fence = Arc::new(LaunchFence::new());
    let worker = DispatchWorker::new(
        stores,
        fence.clone(),
        Arc::new(NeverResolve),
        Arc::new(ProfileMasterKey::from_base64(1, &STANDARD.encode([7; 32])).unwrap()),
        ResetOrigin::new("https://books.example").unwrap(),
    );
    assert_eq!(worker.step().await, WorkerStep::Stopped);
    let serial = fence.try_dispatch_worker().unwrap();
    // A stopped dispatcher must yield to the test sender even while busy.
    assert_eq!(worker.step().await, WorkerStep::Stopped);
    drop(serial);
    assert_eq!(worker.step().await, WorkerStep::Stopped);
    for (scope, expected) in [
        (LaunchScope::Dispatch, WorkerStep::Busy),
        (LaunchScope::OperatorTest(7), WorkerStep::Stopped),
    ] {
        let (fence, _) = crate::services::launch::tests::armed(scope);
        let fence = Arc::new(fence);
        let worker = DispatchWorker::new(
            DispatchStores::lazy_fixture(),
            fence.clone(),
            Arc::new(NeverResolve),
            Arc::new(ProfileMasterKey::from_base64(1, &STANDARD.encode([7; 32])).unwrap()),
            ResetOrigin::new("https://books.example").unwrap(),
        );
        let serial = fence.try_dispatch_worker().unwrap();
        assert_eq!(worker.step().await, expected);
        drop(serial);
        if matches!(scope, LaunchScope::OperatorTest(_)) {
            assert_eq!(worker.step().await, WorkerStep::Stopped);
        }
        fence.retire().unwrap();
        assert_eq!(worker.step().await, WorkerStep::Stopped);
    }
    let (sender, receiver) = watch::channel(true);
    worker.run(receiver).await;
    drop(sender);
}

#[test]
fn retry_classification_never_retries_a_charged_or_unknown_reservation() {
    use QuotaDecision::*;
    assert_eq!(quota_action(Reserved), QuotaAction::Proceed);
    assert_eq!(quota_action(AlreadyReserved), QuotaAction::Quarantine);
    assert_eq!(quota_action(StaleClaim), QuotaAction::Quarantine);
    assert_eq!(
        quota_action(GlobalPace),
        QuotaAction::Defer(DeferReason::GlobalPace)
    );
    assert_eq!(
        quota_action(PasswordResetRecipientCooldown),
        QuotaAction::Defer(DeferReason::RecipientCooldown)
    );
    assert_eq!(
        quota_action(PasswordResetRecipientDaily),
        QuotaAction::Cancel
    );
    assert_eq!(quota_action(PasswordResetIpDaily), QuotaAction::Cancel);
    assert_eq!(quota_action(CostEmergencyStop), QuotaAction::Stop);
    assert_eq!(quota_action(DispatchNotAuthorized), QuotaAction::Stop);
    assert_eq!(quota_action(KeyMismatch), QuotaAction::Stop);
}

#[test]
fn registration_sources_cannot_be_substituted_or_reused_after_revision_change() {
    use crate::domain::quota::identity::QuotaKeySigner;
    use tor_contracts::{auth::UserId, mail::MailIntent, paid_delivery::PositiveId};

    let claim = MailClaim {
        id: 1,
        generation: 1,
        intent: MailIntent {
            purpose: MailPurpose::RegistrationConfirmation,
            event_id: PositiveId::new(1).unwrap(),
            recipient: UserId::new(1).unwrap(),
        },
    };
    let keys = QuotaKeySigner::from_hex(&"4f".repeat(32))
        .unwrap()
        .keys("reader@example.invalid", None)
        .unwrap();
    let reset =
        SourceDecision::PasswordReset(ResolvedReset::new("reader@example.invalid".into(), keys));
    assert!(ResolvedMail::from_decision(claim, reset).is_err());
    let resolved = |revision| {
        ResolvedMail::from_decision(
            claim,
            SourceDecision::RegistrationConfirmation(
                ResolvedRegistration::new("reader@example.invalid".into(), keys, revision).unwrap(),
            ),
        )
        .ok()
        .unwrap()
    };
    assert!(resolved(1).same_source(&resolved(1)));
    assert!(!resolved(1).same_source(&resolved(2)));
    assert!(ResolvedRegistration::new("reader@example.invalid".into(), keys, 0).is_none());
    assert_eq!(NeverResolve.purposes(), &[MailPurpose::PasswordReset]);
}

#[test]
fn support_requires_exact_source_and_never_uses_registration_or_reset() {
    use crate::domain::quota::identity::QuotaKeySigner;
    use tor_contracts::{auth::UserId, mail::MailIntent, paid_delivery::PositiveId};

    let claim = MailClaim {
        id: 1,
        generation: 1,
        intent: MailIntent {
            purpose: MailPurpose::SupportReply,
            event_id: PositiveId::new(1).unwrap(),
            recipient: UserId::new(2).unwrap(),
        },
    };
    let signer = QuotaKeySigner::from_hex(&"4f".repeat(32)).unwrap();
    let address = "reader@example.invalid";
    let generic = signer.keys(address, None).unwrap();
    assert!(ResolvedSupport::new(claim.intent, address.into(), generic).is_none());
    let resolved = |intent, revision, digest| {
        let keys = signer
            .keys_for_support_reply(intent, address, revision, digest)
            .unwrap();
        SourceDecision::SupportReply(ResolvedSupport::new(intent, address.into(), keys).unwrap())
    };
    let reset = SourceDecision::PasswordReset(ResolvedReset::new(address.into(), generic));
    assert!(ResolvedMail::from_decision(claim, reset).is_err());
    let foreign = MailIntent {
        event_id: PositiveId::new(3).unwrap(),
        ..claim.intent
    };
    assert!(ResolvedMail::from_decision(claim, resolved(foreign, 1, [1; 32])).is_err());
    let original = ResolvedMail::from_decision(claim, resolved(claim.intent, 1, [1; 32]))
        .ok()
        .unwrap();
    for (revision, digest, same) in [
        (1, [1; 32], true),
        (2, [1; 32], false),
        (1, [2; 32], false),
    ] {
        let next = ResolvedMail::from_decision(claim, resolved(claim.intent, revision, digest))
            .ok()
            .unwrap();
        assert_eq!(original.same_source(&next), same);
    }
}
