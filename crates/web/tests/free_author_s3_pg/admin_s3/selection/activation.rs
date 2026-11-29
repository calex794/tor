//! Synthetic owner approvals and real A-issued proof on disposable PG18.
use super::{intent, pg, proof, BUCKET, PASSWORD};
use std::{
    process::{Command, Output},
    sync::Arc,
};
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{
        generate_session_token, session_token_digest, verify_password_for_step_up,
    },
};
use tor_storage::repositories::admin_s3_profiles::{
    selection::{
        activation::{
            reconcile::StoppedFreeS3Reconciler, FreeActivationIntent, FreeActivationReceipt,
        },
        SelectionAction, SelectionError,
    },
    AdminS3Error, PgAdminS3Profiles,
};

#[path = "activation/reconcile_crash.rs"]
mod reconcile_crash;
#[path = "activation/reconcile_failure.rs"]
mod reconcile_failure;

const PROVIDER: [u8; 32] = [7; 32];
const RECOVERY: [u8; 32] = [8; 32];
const OWNER_URL: &str = "postgresql://tor_migrator:tor-ci-migrate@127.0.0.1:5432/tor_ci";
const APP_URL: &str = "postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci";

fn isolated_psql(url: &str, sql: &str) -> Output {
    assert!(matches!(url, OWNER_URL | APP_URL));
    Command::new("psql")
        .args([
            "-X",
            "-A",
            "-t",
            "-q",
            "-v",
            "ON_ERROR_STOP=1",
            "-v",
            "VERBOSITY=verbose",
            "--dbname",
            url,
            "--command",
            sql,
        ])
        .output()
        .expect("disposable PostgreSQL client")
}

fn approval_sql(review: i64, generation: [u8; 12]) -> String {
    format!(
        "INSERT INTO admin_s3_free_activation_approvals
         (review_revision,bucket,selected_nonce,provider_sha256,recovery_sha256)
         VALUES({review},'{BUCKET}',decode('{}','hex'),decode('{}','hex'),decode('{}','hex'))
         RETURNING approval_id",
        hex::encode(generation),
        hex::encode(PROVIDER),
        hex::encode(RECOVERY)
    )
}

fn owner_sql(sql: &str) -> String {
    let output = isolated_psql(OWNER_URL, sql);
    assert!(output.status.success(), "isolated owner statement failed");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn approval(review: i64, generation: [u8; 12]) -> i64 {
    owner_sql(&approval_sql(review, generation))
        .parse()
        .unwrap()
}

fn activation_intent(
    expected: i64,
    review: i64,
    generation: [u8; 12],
    approval_id: i64,
) -> FreeActivationIntent<'static> {
    FreeActivationIntent {
        expected_activation_revision: expected,
        review_revision: review,
        expected_bucket: BUCKET,
        generation,
        approval_id,
        provider_sha256: PROVIDER,
        recovery_sha256: RECOVERY,
    }
}

async fn activation_proof(
    accounts: &PgAccounts,
    actor: i64,
    session: &[u8; 32],
    request: &FreeActivationIntent<'_>,
) -> String {
    let hash = accounts
        .password_hash_for_user(actor)
        .await
        .unwrap()
        .unwrap();
    let verified = verify_password_for_step_up(PASSWORD, &hash).unwrap();
    accounts
        .issue_administrator_s3_free_activation_step_up(
            actor,
            session,
            &verified,
            request.expected_activation_revision,
            &request.digest(),
        )
        .await
        .unwrap()
}

// Create only a historical synthetic attestation in the exact isolated
// owner database. The insert-stamping trigger is restored in the same
// transaction; the production admission procedure is never changed.
fn expired_approval(review: i64, generation: [u8; 12]) -> i64 {
    owner_sql(&format!(
        "BEGIN;
         ALTER TABLE admin_s3_free_activation_approvals
             DISABLE TRIGGER admin_s3_free_approval_owner;
         INSERT INTO admin_s3_free_activation_approvals
             (review_revision,bucket,selected_nonce,provider_sha256,recovery_sha256,
              approved_at,expires_at)
         VALUES({review},'{BUCKET}',decode('{}','hex'),decode('{}','hex'),decode('{}','hex'),
                now()-INTERVAL '16 minutes',now()-INTERVAL '1 minute')
         RETURNING approval_id;
         ALTER TABLE admin_s3_free_activation_approvals
             ENABLE TRIGGER admin_s3_free_approval_owner;
         COMMIT;",
        hex::encode(generation),
        hex::encode(PROVIDER),
        hex::encode(RECOVERY)
    ))
    .parse()
    .unwrap()
}

fn assert_proof_unused(db: &str, session: &[u8; 32]) {
    assert_eq!(
        pg(
            db,
            &format!(
                "SELECT step_up_used_at IS NULL FROM sessions WHERE token_hash=decode('{}','hex')",
                hex::encode(session)
            ),
        ),
        "t"
    );
}

async fn check_activation_negative_controls(
    db: &str,
    accounts: &PgAccounts,
    profiles: &PgAdminS3Profiles,
    actor: i64,
    session: &[u8; 32],
    generation: [u8; 12],
    first: &FreeActivationIntent<'_>,
) {
    let expired = activation_intent(1, 4, generation, expired_approval(4, generation));
    let token = activation_proof(accounts, actor, session, &expired).await;
    assert_eq!(
        profiles
            .record_free_activation(session, &token, &expired)
            .await,
        Err(SelectionError::Conflict)
    );
    assert_proof_unused(db, session);

    let hash = accounts
        .password_hash_for_user(actor)
        .await
        .unwrap()
        .unwrap();
    let verified = verify_password_for_step_up(PASSWORD, &hash).unwrap();
    // Same exact digest and revision, but issued for the stopped review
    // scope. It must not be accepted for activation.
    let token = accounts
        .issue_administrator_s3_selection_step_up(
            actor,
            session,
            &verified,
            first.expected_activation_revision,
            &first.digest(),
        )
        .await
        .unwrap();
    assert_eq!(
        profiles
            .record_free_activation(session, &token, first)
            .await,
        Err(SelectionError::Profile(AdminS3Error::StepUpRequired))
    );
    assert_proof_unused(db, session);
    assert!(profiles.recorded_free_activation().await.unwrap().is_none());
    println!("S3_ADMIN_FREE_ACTIVATION_NEGATIVE_CONTROLS_PG_OK");
}

pub(super) async fn check_durable_free_activation(
    db: &str,
    accounts: &PgAccounts,
    profiles: &PgAdminS3Profiles,
    actor: i64,
    session: [u8; 32],
    initial: [u8; 12],
    rotated: [u8; 12],
) {
    // All credentials and report hashes below are synthetic CI fixtures.
    // The operator role is used only in the exact isolated test database.
    let url = std::env::var("MIGRATOR_URL").unwrap();
    assert_eq!(url, OWNER_URL);
    assert_eq!(db, APP_URL);
    let reconciler = StoppedFreeS3Reconciler::new(BUCKET).unwrap();
    assert!(reconciler
        .reconcile(profiles, None)
        .await
        .unwrap()
        .is_none());
    assert!(profiles.recorded_free_activation().await.unwrap().is_none());
    assert!(matches!(
        profiles
            .prepare_recorded_free_generation(2, 4, BUCKET, initial)
            .await,
        Err(SelectionError::Conflict)
    ));

    let missing = activation_intent(1, 4, initial, i64::MAX);
    let token = activation_proof(accounts, actor, &session, &missing).await;
    assert_eq!(
        profiles
            .record_free_activation(&session, &token, &missing)
            .await,
        Err(SelectionError::Conflict)
    );
    assert!(profiles.recorded_free_activation().await.unwrap().is_none());

    // Even accidental restoration of broad table grants cannot let the
    // app create an independent operator attestation.
    owner_sql("GRANT INSERT ON admin_s3_free_activation_approvals TO tor_app");
    let denied = isolated_psql(db, &approval_sql(4, initial));
    owner_sql("REVOKE INSERT ON admin_s3_free_activation_approvals FROM tor_app");
    assert!(!denied.status.success());
    let error = String::from_utf8_lossy(&denied.stderr);
    assert!(error.contains("42501"));
    assert!(error.contains("S3 activation approval requires migration owner"));
    let id = approval(4, initial);
    let first = activation_intent(1, 4, initial, id);
    check_activation_negative_controls(db, accounts, profiles, actor, &session, initial, &first)
        .await;
    let wrong = FreeActivationIntent {
        recovery_sha256: [9; 32],
        ..first
    };
    let token = activation_proof(accounts, actor, &session, &wrong).await;
    assert_eq!(
        profiles
            .record_free_activation(&session, &token, &wrong)
            .await,
        Err(SelectionError::Conflict)
    );
    assert_proof_unused(db, &session);
    let token = activation_proof(accounts, actor, &session, &first).await;
    assert_eq!(
        profiles
            .record_free_activation(&session, &token, &wrong)
            .await,
        Err(SelectionError::Profile(AdminS3Error::StepUpRequired))
    );
    assert_proof_unused(db, &session);
    let recorded = profiles
        .record_free_activation(&session, &token, &first)
        .await
        .unwrap();
    assert_eq!(recorded.activation_revision, 2);
    assert_eq!(recorded.review_revision, 4);
    assert_eq!(recorded.generation, initial);
    let (receipt, pinned) = reconciler
        .reconcile(profiles, Some(&recorded))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(receipt, recorded);
    assert_eq!(pinned.generation(), initial);
    assert!(matches!(
        reconciler.reconcile(profiles, None).await,
        Err(SelectionError::Conflict)
    ));
    let other = StoppedFreeS3Reconciler::new("other-bucket").unwrap();
    assert!(matches!(
        other.reconcile(profiles, Some(&recorded)).await,
        Err(SelectionError::Profile(AdminS3Error::Invalid))
    ));
    assert_eq!(
        profiles
            .record_free_activation(&session, &token, &first)
            .await,
        Err(SelectionError::Profile(AdminS3Error::StepUpRequired))
    );

    let select = intent(SelectionAction::Select, 4, rotated);
    let token = proof(accounts, actor, &session, &select).await;
    let reviewed = profiles
        .review_generation(&session, &token, &select)
        .await
        .unwrap();
    assert_eq!(reviewed.revision, 5);
    assert_eq!(
        profiles.recorded_free_activation().await.unwrap(),
        Some(recorded.clone())
    );
    let recovered = PgAdminS3Profiles::new(accounts.pool().clone());
    let (_, unchanged) = reconciler
        .reconcile(&recovered, Some(&recorded))
        .await
        .unwrap()
        .unwrap();
    assert!(Arc::ptr_eq(&pinned, &unchanged));
    // The review has moved, but the committed authorization has not.
    reconcile_crash::recover_then_kill(db, &recorded);
    let old = recovered
        .prepare_recorded_free_generation(2, 4, BUCKET, initial)
        .await
        .unwrap();
    assert_eq!(old.revision(), initial);
    assert!(old.secret_access_key() == "CI_TEST_SECRET_000000000000");
    let old_snapshot = recovered
        .prepare_recorded_free_snapshot(2, 4, BUCKET, initial)
        .await
        .unwrap();
    assert_eq!(old_snapshot.review_revision(), 4);
    assert_eq!(old_snapshot.generation(), initial);
    assert_eq!(old_snapshot.bucket(), BUCKET);
    assert!(matches!(
        recovered
            .prepare_recorded_free_snapshot(2, 5, BUCKET, rotated)
            .await,
        Err(SelectionError::Conflict)
    ));
    assert!(matches!(
        recovered
            .prepare_recorded_free_generation(2, 4, "other-bucket", initial)
            .await,
        Err(SelectionError::Conflict)
    ));
    let stale = activation_intent(2, 4, initial, id);
    let token = activation_proof(accounts, actor, &session, &stale).await;
    assert_eq!(
        profiles
            .record_free_activation(&session, &token, &stale)
            .await,
        Err(SelectionError::Conflict)
    );

    let id = approval(5, rotated);
    let next = activation_intent(2, 5, rotated, id);
    let second = session_token_digest(&generate_session_token());
    pg(
        db,
        &format!(
            "INSERT INTO sessions(user_id,token_hash,expires_at)
             VALUES({actor},decode('{}','hex'),now()+INTERVAL '1 hour')",
            hex::encode(second)
        ),
    );
    let token = activation_proof(accounts, actor, &session, &next).await;
    let second_token = activation_proof(accounts, actor, &second, &next).await;
    let (a, b) = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        tokio::join!(
            profiles.record_free_activation(&session, &token, &next),
            profiles.record_free_activation(&second, &second_token, &next)
        )
    })
    .await
    .expect("bounded concurrent activation recording");
    assert!(
        (a.is_ok() && b == Err(SelectionError::Conflict))
            || (b.is_ok() && a == Err(SelectionError::Conflict))
    );
    let current = recovered.recorded_free_activation().await.unwrap().unwrap();
    assert_eq!(current.activation_revision, 3);
    assert_eq!(current.review_revision, 5);
    assert_eq!(current.generation, rotated);
    reconcile_failure::check_blocked_refresh(db, &recovered, &reconciler, &current).await;
    assert_eq!(pinned.generation(), initial);
    // Two refreshes for one committed receipt reuse exactly one local Arc.
    let (a, b) = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        tokio::join!(
            reconciler.reconcile(&recovered, Some(&current)),
            reconciler.reconcile(&recovered, Some(&current))
        )
    })
    .await
    .expect("bounded concurrent reconciliation");
    let (a_receipt, active_prepared) = a.unwrap().unwrap();
    let (b_receipt, duplicate) = b.unwrap().unwrap();
    assert_eq!(a_receipt, current);
    assert_eq!(b_receipt, current);
    assert!(Arc::ptr_eq(&active_prepared, &duplicate));
    assert!(!Arc::ptr_eq(&pinned, &active_prepared));
    assert_eq!(pinned.generation(), initial);
    assert_eq!(active_prepared.generation(), rotated);
    // A cold reconciler rejects a receipt superseded before refresh.
    let restarted = StoppedFreeS3Reconciler::new(BUCKET).unwrap();
    assert!(matches!(
        restarted.reconcile(&recovered, Some(&recorded)).await,
        Err(SelectionError::Conflict)
    ));
    let (restart_receipt, restart_snapshot) = restarted
        .reconcile(&recovered, Some(&current))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(restart_receipt, current);
    assert_eq!(restart_snapshot.generation(), rotated);
    reconcile_crash::recover_then_kill(db, &current);
    assert!(matches!(
        recovered
            .prepare_recorded_free_generation(2, 4, BUCKET, initial)
            .await,
        Err(SelectionError::Conflict)
    ));
    let new = recovered
        .prepare_recorded_free_generation(3, 5, BUCKET, rotated)
        .await
        .unwrap();
    assert!(new.secret_access_key() == "CI_TEST_SELECTION_ROTATION_0001");
    let new_snapshot = recovered
        .prepare_recorded_free_snapshot(3, 5, BUCKET, rotated)
        .await
        .unwrap();
    assert_eq!(new_snapshot.review_revision(), 5);
    assert_eq!(new_snapshot.generation(), rotated);
    assert_eq!(old_snapshot.generation(), initial);
    assert!(matches!(
        recovered
            .prepare_recorded_free_snapshot(2, 4, BUCKET, initial)
            .await,
        Err(SelectionError::Conflict)
    ));

    let rollback = intent(SelectionAction::Rollback, 5, initial);
    let token = proof(accounts, actor, &session, &rollback).await;
    assert_eq!(
        profiles
            .review_generation(&session, &token, &rollback)
            .await
            .unwrap()
            .revision,
        6
    );
    assert_eq!(
        profiles.recorded_free_activation().await.unwrap(),
        Some(current.clone())
    );
    let id = approval(6, initial);
    let rollback = activation_intent(3, 6, initial, id);
    let token = activation_proof(accounts, actor, &session, &rollback).await;
    let restored = profiles
        .record_free_activation(&session, &token, &rollback)
        .await
        .unwrap();
    assert_eq!(restored.activation_revision, 4);
    assert_eq!(restored.review_revision, 6);
    assert_eq!(restored.generation, initial);
    let (_, rolled_back) = reconciler
        .reconcile(&recovered, Some(&restored))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rolled_back.generation(), pinned.generation());
    assert_eq!(rolled_back.review_revision(), 6);
    assert_eq!(active_prepared.generation(), rotated);
    assert!(matches!(
        reconciler.reconcile(&recovered, Some(&current)).await,
        Err(SelectionError::Conflict)
    ));
    // A mismatch in approval ID is rejected even when review and nonce match.
    let forged = FreeActivationReceipt {
        approval_id: restored.approval_id + 1,
        ..restored.clone()
    };
    assert!(matches!(
        restarted.reconcile(&recovered, Some(&forged)).await,
        Err(SelectionError::Conflict)
    ));
    let (restart_receipt, _) = restarted
        .reconcile(&recovered, Some(&restored))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(restart_receipt, restored);
    reconcile_crash::recover_then_kill(db, &restored);
    println!("S3_ADMIN_STOPPED_FREE_PROCESS_RESTART_PG_OK");
    let restored_key = recovered
        .prepare_recorded_free_generation(4, 6, BUCKET, initial)
        .await
        .unwrap();
    assert!(restored_key.secret_access_key() == old.secret_access_key());
    let restored_snapshot = recovered
        .prepare_recorded_free_snapshot(4, 6, BUCKET, initial)
        .await
        .unwrap();
    assert_eq!(restored_snapshot.review_revision(), 6);
    assert_eq!(restored_snapshot.generation(), old_snapshot.generation());
    assert_eq!(new_snapshot.generation(), rotated);
    assert_eq!(
        pg(db, "SELECT count(*) FROM admin_s3_profiles WHERE active"),
        "0"
    );
    println!("S3_ADMIN_STOPPED_FREE_RECONCILIATION_PG_OK");
    println!("S3_ADMIN_DURABLE_FREE_AUTHORIZATION_PG_OK");
}
