//! Fresh disposable operator-test and delivery-gated dispatch activation.
use super::*;
use tor_mail::{
    domain::launch::{LaunchScope, LaunchSnapshot},
    repositories::{
        cost::{admin::MonthReconciliation, PgMailCost},
        launch::{DispatchDelivery, PgMailLaunch},
    },
    services::launch::LaunchFence,
};

async fn reconcile(
    pool: &PgPool,
    session: &[u8; 32],
    reconciliation: &mut MonthReconciliation,
    month: &str,
    evidence: [u8; 32],
) {
    let cost = PgMailCost::new(pool.clone());
    let revision = cost.admin_view(session).await.unwrap().revision;
    reconciliation.usage.reserved_attempts = sqlx::query_scalar(
        "SELECT reserved_attempts FROM mail_cost_months WHERE month_start=$1::date",
    )
    .bind(month)
    .fetch_one(pool)
    .await
    .unwrap();
    reconciliation.evidence_sha256 = evidence;
    cost.admin_reconcile_month(session, revision, reconciliation)
        .await
        .unwrap();
}

async fn activate(
    pool: &PgPool,
    session: &[u8; 32],
    profile_digest: &[u8; 32],
    scope: LaunchScope,
    delivery: Option<DispatchDelivery<'_>>,
) -> (LaunchFence, LaunchSnapshot) {
    let launch = PgMailLaunch::new(pool.clone());
    let fence = LaunchFence::new();
    let stopped = launch.snapshot().await.unwrap().unwrap();
    if let Some(delivery) = delivery {
        launch
            .admin_check_dispatch_delivery(session, &stopped, delivery)
            .await
            .unwrap();
    }
    let challenge = fence.begin_review(&stopped, scope, *session).unwrap();
    let intent = fence
        .confirm_review(
            &challenge,
            session,
            &stopped,
            stopped.evidence(),
            profile_digest,
        )
        .unwrap();
    let proof = "w".repeat(43);
    let proof_hash: [u8; 32] = Sha256::digest(proof.as_bytes()).into();
    let activation = intent.proof_digest();
    // Exact-intent password proof in the disposable DB only.
    sqlx::query(
        "UPDATE sessions SET step_up_proof_hash=$1,step_up_scope=$2,
         step_up_resource_id=1,step_up_revision=$3,step_up_payload_digest=$4,
         step_up_issued_at=clock_timestamp(),step_up_expires_at=clock_timestamp()+interval '2 minutes',
         step_up_used_at=NULL WHERE token_hash=$5",
    )
    .bind(proof_hash.as_slice())
    .bind(tor_contracts::auth::MAIL_ACTIVATION_STEP_UP_SCOPE)
    .bind(intent.policy_revision())
    .bind(activation.as_slice())
    .bind(session.as_slice())
    .execute(pool)
    .await
    .unwrap();
    launch
        .admin_activate_with_delivery(session, &proof, &intent, delivery)
        .await
        .unwrap();
    let active = launch.snapshot().await.unwrap().unwrap();
    fence.complete_activation(intent, &active).unwrap();
    (fence, active)
}

pub(super) async fn activate_support_dispatch(
    pool: &PgPool,
    session: &[u8; 32],
    profile_digest: &[u8; 32],
    actor: i64,
    reconciliation: &mut MonthReconciliation,
    month: &str,
    evidence: [[u8; 32]; 2],
) -> LaunchFence {
    let launch = PgMailLaunch::new(pool.clone());
    let signer = QuotaKeySigner::from_hex(&"4f".repeat(32)).unwrap();
    let address: String = sqlx::query_scalar("SELECT email_normalized FROM users WHERE id=$1")
        .bind(actor)
        .fetch_one(pool)
        .await
        .unwrap();
    // A prior dispatch activation cannot authorize a second dispatch.
    // Obtain a new diagnostic receipt through the real repository/fence.
    reconcile(pool, session, reconciliation, month, evidence[0]).await;
    let (test_fence, active) = activate(
        pool,
        session,
        profile_digest,
        LaunchScope::OperatorTest(actor),
        None,
    )
    .await;
    let grant = test_fence
        .authorize_operator_test(&active, actor, session)
        .unwrap();
    let receipt = launch
        .reserve_operator_test(&grant, &address, &signer)
        .await
        .unwrap();
    let start = launch
        .prepare_operator_test(&grant, &receipt, &address, &signer)
        .await
        .unwrap();
    let marker: String = sqlx::query_scalar(
        "SELECT marker FROM mail_feedback_attempts WHERE outbox_id=$1 AND generation=$2",
    )
    .bind(receipt.outbox_id())
    .bind(receipt.generation())
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(start.marker(), format!("<tor-{marker}@pandaolate.ru>"));
    let code = signer.operator_delivery_code(&marker);
    let completion = test_fence.consume_operator_test_start(start).unwrap();
    // Simulated SMTP acknowledgement only; the worker SMTP acceptance
    // remains a separate slice. No network or provider credentials.
    assert!(launch
        .finish_operator_test(
            &completion,
            MailOutcome::Accepted,
            Some("ci-support-receipt")
        )
        .await
        .unwrap());
    PgMailCost::new(pool.clone())
        .admin_stop(session)
        .await
        .unwrap();
    reconcile(pool, session, reconciliation, month, evidence[1]).await;
    let (fence, _) = activate(
        pool,
        session,
        profile_digest,
        LaunchScope::Dispatch,
        Some(DispatchDelivery::new(&code, &address, &signer)),
    )
    .await;
    fence
}
