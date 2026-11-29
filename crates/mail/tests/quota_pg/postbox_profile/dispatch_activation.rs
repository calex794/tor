//! Disposable activation fixture shared by reset/registration and support grants.
use super::*;

pub(super) async fn activate_dispatch(
    pool: &PgPool,
    session: &[u8; 32],
    profile_digest: &[u8; 32],
    reconciliation: &mut tor_mail::repositories::cost::admin::MonthReconciliation,
    month: &str,
    evidence: [u8; 32],
) -> (
    tor_mail::services::launch::LaunchFence,
    tor_mail::domain::launch::LaunchSnapshot,
    [u8; 32],
) {
    use tor_mail::{
        repositories::{cost::PgMailCost, launch::PgMailLaunch},
        services::launch::{LaunchFence, LaunchScope},
    };

    let cost = PgMailCost::new(pool.clone());
    let launch = PgMailLaunch::new(pool.clone());
    let fence = LaunchFence::new();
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
    let stopped = launch.snapshot().await.unwrap().unwrap();
    let challenge = fence
        .begin_review(&stopped, LaunchScope::Dispatch, *session)
        .unwrap();
    let intent = fence
        .confirm_review(
            &challenge,
            session,
            &stopped,
            &reconciliation.evidence_sha256,
            profile_digest,
        )
        .unwrap();
    let proof = "z".repeat(43);
    let proof_hash: [u8; 32] = Sha256::digest(proof.as_bytes()).into();
    let activation = intent.proof_digest();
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
        .admin_activate(session, &proof, &intent)
        .await
        .unwrap();
    let active = launch.snapshot().await.unwrap().unwrap();
    fence.complete_activation(intent, &active).unwrap();

    (fence, active, activation)
}
