use super::*;
use crate::domain::launch::LaunchBinding;

const SESSION: [u8; 32] = [9; 32];

fn stopped() -> LaunchSnapshot {
    LaunchSnapshot {
        binding: LaunchBinding {
            postmaster_epoch: 100,
            database_oid: 20,
            profile_digest: [3; 32],
            month: "2026-11-01".into(),
            evidence: [4; 32],
            reconciliation_revision: 7,
            limits: [10000, 30000, 40000, 50000],
            pricing: [0, 0, 8032],
            reconciled_attempts: 42,
        },
        policy_revision: 7,
        activation_digest: None,
        enabled: false,
        boundary_pause: false,
        reserved_attempts: 42,
        room_for_reservation: true,
        within_budget: true,
    }
}

pub(crate) fn armed(scope: LaunchScope) -> (LaunchFence, LaunchSnapshot) {
    let gate = LaunchFence::new();
    let mut snapshot = stopped();
    let challenge = gate.begin_review(&snapshot, scope, SESSION).unwrap();
    let intent = gate
        .confirm_review(
            &challenge,
            &SESSION,
            &snapshot,
            snapshot.evidence(),
            snapshot.profile_digest(),
        )
        .unwrap();
    snapshot.enabled = true;
    snapshot.policy_revision += 1;
    snapshot.activation_digest = Some(intent.proof_digest());
    gate.complete_activation(intent, &snapshot).unwrap();
    (gate, snapshot)
}

#[test]
fn restored_enabled_database_and_new_process_are_stopped() {
    let (gate, mut current) = armed(LaunchScope::Dispatch);
    gate.permit_reservation(&current, LaunchScope::Dispatch)
        .unwrap();
    current.reserved_attempts += 1;
    gate.consume_counter(&current, LaunchScope::Dispatch)
        .unwrap();
    let restarted = LaunchFence::new();
    assert_eq!(
        restarted.permit_reservation(&current, LaunchScope::Dispatch),
        Err(LaunchError::Stopped)
    );
    assert_eq!(
        restarted.begin_review(&current, LaunchScope::Dispatch, SESSION),
        Err(LaunchError::NotReady)
    );
}

#[test]
fn external_review_is_exact_session_bound_and_single_use() {
    let gate = LaunchFence::new();
    let snapshot = stopped();
    let challenge = gate
        .begin_review(&snapshot, LaunchScope::Dispatch, SESSION)
        .unwrap();
    assert_eq!(
        gate.confirm_review(
            &challenge,
            &[8; 32],
            &snapshot,
            snapshot.evidence(),
            snapshot.profile_digest(),
        )
        .err(),
        Some(LaunchError::Conflict)
    );
    assert_eq!(
        gate.confirm_review(
            &challenge,
            &SESSION,
            &snapshot,
            snapshot.evidence(),
            snapshot.profile_digest(),
        )
        .err(),
        Some(LaunchError::Stopped)
    );
    let challenge = gate
        .begin_review(&snapshot, LaunchScope::Dispatch, SESSION)
        .unwrap();
    assert_eq!(
        gate.confirm_review(
            &challenge,
            &SESSION,
            &snapshot,
            &[7; 32],
            snapshot.profile_digest(),
        )
        .err(),
        Some(LaunchError::Conflict)
    );
    let challenge = gate
        .begin_review(&snapshot, LaunchScope::Dispatch, SESSION)
        .unwrap();
    let mut state = gate.state.lock().unwrap();
    let State::Reviewing(review) = &mut *state else {
        panic!("missing review");
    };
    review.started -= REVIEW_LIMIT;
    drop(state);
    assert_eq!(
        gate.confirm_review(
            &challenge,
            &SESSION,
            &snapshot,
            snapshot.evidence(),
            snapshot.profile_digest(),
        )
        .err(),
        Some(LaunchError::Conflict)
    );
}

#[test]
fn test_authority_is_one_use_and_not_a_dispatch_grant() {
    let scope = LaunchScope::OperatorTest(7);
    let (gate, mut snapshot) = armed(scope);
    assert_eq!(
        gate.permit_reservation(&snapshot, LaunchScope::Dispatch),
        Err(LaunchError::Conflict)
    );
    let (gate, active) = armed(scope);
    snapshot = active;
    gate.permit_reservation(&snapshot, scope).unwrap();
    let grant = gate
        .authorize_operator_test(&snapshot, 7, &SESSION)
        .unwrap();
    assert_eq!(grant.actor(), 7);
    assert_eq!(gate.precheck_operator_test(&grant, &snapshot), Ok(()));
    assert!(matches!(
        gate.authorize_operator_test(&snapshot, 7, &SESSION),
        Err(LaunchError::Stopped)
    ));
    assert!(!gate.dispatch_armed());
    assert_eq!(gate.precheck_operator_test(&grant, &snapshot), Ok(()));
    snapshot.reserved_attempts += 1;
    assert_eq!(
        gate.precheck_operator_test(&grant, &snapshot),
        Err(LaunchError::Conflict)
    );
    assert_eq!(
        gate.consume_start(&snapshot, scope),
        Err(LaunchError::Conflict)
    );
}

#[test]
fn restart_rollover_profile_revision_or_counter_rollback_latches_stop() {
    type Alteration = fn(&mut LaunchSnapshot);
    let changes: [Alteration; 10] = [
        |s| s.binding.postmaster_epoch += 1,
        |s| s.binding.database_oid += 1,
        |s| s.binding.profile_digest = [6; 32],
        |s| s.binding.month = "2026-12-01".into(),
        |s| s.binding.evidence = [6; 32],
        |s| s.policy_revision += 1,
        |s| s.reserved_attempts -= 1,
        |s| s.binding.pricing[0] += 1,
        |s| s.boundary_pause = true,
        |s| s.enabled = false,
    ];
    for change in changes {
        let (gate, current) = armed(LaunchScope::Dispatch);
        let mut changed = current.clone();
        change(&mut changed);
        assert_eq!(
            gate.permit_reservation(&changed, LaunchScope::Dispatch),
            Err(LaunchError::Conflict)
        );
        assert_eq!(
            gate.permit_reservation(&current, LaunchScope::Dispatch),
            Err(LaunchError::Stopped)
        );
    }
}

#[test]
fn each_send_start_requires_new_committed_counter_and_explicit_stop_works() {
    let (gate, mut current) = armed(LaunchScope::Dispatch);
    current.reserved_attempts += 1;
    gate.consume_counter(&current, LaunchScope::Dispatch)
        .unwrap();
    assert_eq!(
        gate.consume_counter(&current, LaunchScope::Dispatch),
        Err(LaunchError::Conflict)
    );
    let (gate, current) = armed(LaunchScope::Dispatch);
    gate.stop().unwrap();
    assert_eq!(
        gate.permit_reservation(&current, LaunchScope::Dispatch),
        Err(LaunchError::Stopped)
    );
}

#[test]
fn no_commit_no_approval_and_stop_wins_over_late_commit() {
    let gate = LaunchFence::new();
    let mut snapshot = stopped();
    let challenge = gate
        .begin_review(&snapshot, LaunchScope::Dispatch, SESSION)
        .unwrap();
    let intent = gate
        .confirm_review(
            &challenge,
            &SESSION,
            &snapshot,
            snapshot.evidence(),
            snapshot.profile_digest(),
        )
        .unwrap();
    snapshot.enabled = true;
    snapshot.policy_revision += 1;
    snapshot.activation_digest = Some(intent.proof_digest());
    assert_eq!(
        gate.permit_reservation(&snapshot, LaunchScope::Dispatch),
        Err(LaunchError::Stopped)
    );
    gate.stop().unwrap();
    assert_eq!(
        gate.complete_activation(intent, &snapshot),
        Err(LaunchError::Stopped)
    );
}

#[test]
fn missing_or_different_receipt_and_skipped_counter_are_not_accepted() {
    let (gate, mut current) = armed(LaunchScope::Dispatch);
    current.activation_digest = None;
    assert_eq!(
        gate.permit_reservation(&current, LaunchScope::Dispatch),
        Err(LaunchError::Conflict)
    );
    let (gate, mut current) = armed(LaunchScope::Dispatch);
    current.reserved_attempts += 2;
    assert_eq!(
        gate.consume_counter(&current, LaunchScope::Dispatch),
        Err(LaunchError::Conflict)
    );
}

#[test]
fn dispatch_grant_is_exact_counter_bound_and_local_stop_wins() {
    use crate::domain::MailClaim;
    use tor_contracts::{
        auth::UserId,
        mail::{MailIntent, MailPurpose},
        paid_delivery::PositiveId,
    };

    let (gate, mut snapshot) = armed(LaunchScope::Dispatch);
    let claim = MailClaim {
        id: 7,
        generation: 2,
        intent: MailIntent {
            purpose: MailPurpose::PasswordReset,
            event_id: PositiveId::new(11).unwrap(),
            recipient: UserId::new(13).unwrap(),
        },
    };
    let grant = gate.authorize_dispatch(&snapshot, claim).unwrap();
    assert_eq!(grant.claim(), claim);
    assert!(grant.matches(&snapshot, false));
    assert!(!grant.matches(&snapshot, true));
    snapshot.reserved_attempts += 1;
    assert!(grant.matches(&snapshot, true));
    let prepared = crate::domain::launch::PreparedDispatch::new(
        &grant,
        "fixture-marker".into(),
        Some([1; 32]),
        Instant::now(),
    );
    let start = DispatchStart {
        prepared,
        current: snapshot.clone(),
    };
    gate.stop().unwrap();
    assert_eq!(
        gate.consume_dispatch_start(start),
        Err(LaunchError::Stopped)
    );
    let (gate, snapshot) = armed(LaunchScope::OperatorTest(13));
    assert!(matches!(
        gate.authorize_dispatch(&snapshot, claim),
        Err(LaunchError::Conflict)
    ));
}

#[test]
fn raw_counter_cannot_authorize_dispatch() {
    let (gate, mut current) = armed(LaunchScope::Dispatch);
    current.reserved_attempts += 1;
    assert_eq!(
        gate.consume_start(&current, LaunchScope::Dispatch),
        Err(LaunchError::Conflict)
    );
}

#[test]
fn shutdown_retires_authority_and_rejects_late_activation() {
    let gate = LaunchFence::new();
    let mut snapshot = stopped();
    let challenge = gate
        .begin_review(&snapshot, LaunchScope::Dispatch, SESSION)
        .unwrap();
    let intent = gate
        .confirm_review(
            &challenge,
            &SESSION,
            &snapshot,
            snapshot.evidence(),
            snapshot.profile_digest(),
        )
        .unwrap();
    let original = snapshot.clone();
    snapshot.enabled = true;
    snapshot.policy_revision += 1;
    snapshot.activation_digest = Some(intent.proof_digest());
    gate.retire().unwrap();
    assert_eq!(
        gate.complete_activation(intent, &snapshot),
        Err(LaunchError::Stopped)
    );
    gate.stop().unwrap();
    assert_eq!(
        gate.begin_review(&original, LaunchScope::Dispatch, SESSION),
        Err(LaunchError::Stopped)
    );
    let (active, snapshot) = armed(LaunchScope::Dispatch);
    active.retire().unwrap();
    assert_eq!(
        active.permit_reservation(&snapshot, LaunchScope::Dispatch),
        Err(LaunchError::Stopped)
    );
}

#[test]
fn review_precheck_is_exact_non_consuming_and_never_arms_dispatch() {
    let gate = LaunchFence::new();
    let snapshot = stopped();
    let scope = LaunchScope::Dispatch;
    let challenge = gate.begin_review(&snapshot, scope, SESSION).unwrap();
    let evidence = snapshot.evidence();
    assert_eq!(
        gate.precheck_review(&challenge, &SESSION, &snapshot, scope, evidence),
        Ok(())
    );
    let mut wrong_nonce = challenge;
    wrong_nonce[0] ^= 1;
    assert_eq!(
        gate.precheck_review(&wrong_nonce, &SESSION, &snapshot, scope, evidence),
        Err(LaunchError::Conflict)
    );
    assert_eq!(
        gate.precheck_review(&challenge, &[8; 32], &snapshot, scope, evidence),
        Err(LaunchError::Conflict)
    );
    assert_eq!(
        gate.precheck_review(
            &challenge,
            &SESSION,
            &snapshot,
            LaunchScope::OperatorTest(7),
            evidence,
        ),
        Err(LaunchError::Conflict)
    );
    assert_eq!(
        gate.precheck_review(&challenge, &SESSION, &snapshot, scope, &[6; 32]),
        Err(LaunchError::Conflict)
    );
    let mut changed = snapshot.clone();
    changed.policy_revision += 1;
    assert_eq!(
        gate.precheck_review(&challenge, &SESSION, &changed, scope, evidence),
        Err(LaunchError::Conflict)
    );
    assert_eq!(
        gate.permit_reservation(&snapshot, scope),
        Err(LaunchError::Stopped)
    );
    assert_eq!(
        gate.precheck_review(&challenge, &SESSION, &snapshot, scope, evidence),
        Ok(())
    );
    let intent = gate
        .confirm_review(
            &challenge,
            &SESSION,
            &snapshot,
            evidence,
            snapshot.profile_digest(),
        )
        .unwrap();
    assert_eq!(
        gate.precheck_review(&challenge, &SESSION, &snapshot, scope, evidence),
        Err(LaunchError::Stopped)
    );
    drop(intent);
    let challenge = gate.begin_review(&snapshot, scope, SESSION).unwrap();
    let mut state = gate.state.lock().unwrap();
    let State::Reviewing(review) = &mut *state else {
        panic!("missing review");
    };
    review.started -= REVIEW_LIMIT;
    drop(state);
    assert_eq!(
        gate.precheck_review(&challenge, &SESSION, &snapshot, scope, evidence),
        Err(LaunchError::Conflict)
    );
    gate.retire().unwrap();
    assert_eq!(
        gate.precheck_review(&challenge, &SESSION, &snapshot, scope, evidence),
        Err(LaunchError::Stopped)
    );
}

#[test]
fn operator_test_requires_exact_actor_session_and_live_process() {
    let scope = LaunchScope::OperatorTest(7);
    let (gate, current) = armed(scope);
    assert!(matches!(
        gate.authorize_operator_test(&current, 8, &SESSION),
        Err(LaunchError::Conflict)
    ));
    let (gate, current) = armed(scope);
    assert!(matches!(
        gate.authorize_operator_test(&current, 7, &[8; 32]),
        Err(LaunchError::Conflict)
    ));
    let (gate, current) = armed(scope);
    let mut state = gate.state.lock().unwrap();
    let State::Armed(approval) = &mut *state else {
        panic!("missing approval");
    };
    approval.started -= REVIEW_LIMIT;
    drop(state);
    assert!(matches!(
        gate.authorize_operator_test(&current, 7, &SESSION),
        Err(LaunchError::Conflict)
    ));
    let (gate, current) = armed(scope);
    let grant = gate.authorize_operator_test(&current, 7, &SESSION).unwrap();
    assert_eq!(
        LaunchFence::new().precheck_operator_test(&grant, &current),
        Err(LaunchError::Stopped)
    );
    gate.retire().unwrap();
    assert_eq!(
        gate.precheck_operator_test(&grant, &current),
        Err(LaunchError::Stopped)
    );
    let (gate, current) = armed(LaunchScope::Dispatch);
    assert!(matches!(
        gate.authorize_operator_test(&current, 7, &SESSION),
        Err(LaunchError::Conflict)
    ));
}

#[test]
fn operator_test_witness_is_process_bound_fresh_and_single_use() {
    use crate::domain::launch::{OperatorTestGrant, OperatorTestStart};
    let (gate, current) = armed(LaunchScope::OperatorTest(7));
    let grant = gate.authorize_operator_test(&current, 7, &SESSION).unwrap();
    let mut charged = current.clone();
    charged.reserved_attempts += 1;
    let witness = |observed| OperatorTestStart {
        grant: OperatorTestGrant {
            actor: grant.actor,
            session: grant.session,
            before: grant.before.clone(),
            started: grant.started,
        },
        current: charged.clone(),
        outbox_id: 1,
        recipient: "fixture@example.invalid".into(),
        recipient_key: [6; 32],
        key_binding: [7; 32],
        identity: "fixture".into(),
        marker: format!("<tor-{}@pandaolate.ru>", "a".repeat(64)),
        observed,
    };
    assert!(matches!(
        LaunchFence::new().consume_operator_test_start(witness(Instant::now())),
        Err(LaunchError::Stopped)
    ));
    assert!(gate
        .consume_operator_test_start(witness(Instant::now()))
        .is_ok());
    assert!(matches!(
        gate.consume_operator_test_start(witness(Instant::now())),
        Err(LaunchError::Stopped)
    ));

    let (gate, current) = armed(LaunchScope::OperatorTest(7));
    let grant = gate.authorize_operator_test(&current, 7, &SESSION).unwrap();
    let mut charged = current;
    charged.reserved_attempts += 1;
    let stale = OperatorTestStart {
        grant,
        current: charged,
        outbox_id: 2,
        recipient: "fixture@example.invalid".into(),
        recipient_key: [6; 32],
        key_binding: [7; 32],
        identity: "fixture".into(),
        marker: format!("<tor-{}@pandaolate.ru>", "b".repeat(64)),
        observed: Instant::now()
            .checked_sub(std::time::Duration::from_secs(5))
            .expect("fixture requires a five-second-old observation"),
    };
    assert!(matches!(
        gate.consume_operator_test_start(stale),
        Err(LaunchError::Conflict)
    ));
}

#[test]
fn duplicate_confirmation_cannot_revoke_the_winning_activation() {
    let gate = LaunchFence::new();
    let mut snapshot = stopped();
    let challenge = gate
        .begin_review(&snapshot, LaunchScope::Dispatch, SESSION)
        .unwrap();
    let confirm = || {
        gate.confirm_review(
            &challenge,
            &SESSION,
            &snapshot,
            snapshot.evidence(),
            snapshot.profile_digest(),
        )
    };
    let intent = confirm().unwrap();
    assert!(matches!(confirm(), Err(LaunchError::Stopped)));
    snapshot.enabled = true;
    snapshot.policy_revision += 1;
    snapshot.activation_digest = Some(intent.proof_digest());
    gate.complete_activation(intent, &snapshot).unwrap();
    assert!(matches!(
        gate.confirm_review(
            &challenge,
            &SESSION,
            &snapshot,
            snapshot.evidence(),
            snapshot.profile_digest(),
        ),
        Err(LaunchError::Stopped)
    ));
    assert!(gate.dispatch_armed());
}
