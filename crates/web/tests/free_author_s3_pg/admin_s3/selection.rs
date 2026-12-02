//! Real A-issued proofs and PG CAS in the existing isolated S349 fixture.
use super::pg;
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{
        generate_session_token, session_token_digest, verify_password_for_step_up,
    },
};
use tor_storage::repositories::admin_s3_profiles::{
    connection_intent_digest,
    selection::{SelectionAction, SelectionError, SelectionIntent},
    AdminS3Error, PgAdminS3Profiles,
};

#[path = "selection/activation.rs"]
mod activation;

const BUCKET: &str = "ci-s3-candidate";
const PASSWORD: &str = "isolated-free-s3-password";

async fn proof(
    accounts: &PgAccounts,
    actor: i64,
    session: &[u8; 32],
    intent: &SelectionIntent<'_>,
) -> String {
    let hash = accounts
        .password_hash_for_user(actor)
        .await
        .unwrap()
        .unwrap();
    let verified = verify_password_for_step_up(PASSWORD, &hash).unwrap();
    accounts
        .issue_administrator_s3_selection_step_up(
            actor,
            session,
            &verified,
            intent.expected_revision,
            &intent.digest(),
        )
        .await
        .unwrap()
}

fn intent(action: SelectionAction, revision: i64, target: [u8; 12]) -> SelectionIntent<'static> {
    SelectionIntent {
        action,
        expected_revision: revision,
        expected_bucket: BUCKET,
        target,
    }
}

pub(super) async fn check_stopped_selection(
    db: &str,
    accounts: &PgAccounts,
    profiles: &PgAdminS3Profiles,
    actor: i64,
    session: [u8; 32],
    older: [u8; 12],
    latest: [u8; 12],
) {
    let empty = profiles.selection_state().await.unwrap();
    assert_eq!(empty.revision, 1);
    assert_eq!(empty.selected, None);
    assert!(matches!(
        profiles
            .prepare_reviewed_generation(1, BUCKET, latest)
            .await,
        Err(SelectionError::Conflict)
    ));
    let stale = intent(SelectionAction::Select, 1, older);
    let token = proof(accounts, actor, &session, &stale).await;
    assert_eq!(
        profiles.review_generation(&session, &token, &stale).await,
        Err(SelectionError::Conflict)
    );
    assert_eq!(profiles.selection_state().await.unwrap(), empty);

    let choose = intent(SelectionAction::Select, 1, latest);
    // Proof binds exact target, revision and action; it cannot select a
    // different generation even if the latest candidate exists.
    assert_eq!(
        profiles.review_generation(&session, &token, &choose).await,
        Err(SelectionError::Profile(AdminS3Error::StepUpRequired))
    );
    let token = proof(accounts, actor, &session, &choose).await;
    let second = session_token_digest(&generate_session_token());
    pg(
        db,
        &format!(
            "INSERT INTO sessions(user_id,token_hash,expires_at)
             VALUES({actor},decode('{}','hex'),now()+INTERVAL '1 hour')",
            hex::encode(second)
        ),
    );
    let second_token = proof(accounts, actor, &second, &choose).await;
    let (a, b) = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        tokio::join!(
            profiles.review_generation(&session, &token, &choose),
            profiles.review_generation(&second, &second_token, &choose)
        )
    })
    .await
    .expect("bounded concurrent selection");
    assert!(
        (a.is_ok() && b == Err(SelectionError::Conflict))
            || (b.is_ok() && a == Err(SelectionError::Conflict))
    );
    let chosen = profiles.selection_state().await.unwrap();
    assert_eq!(chosen.revision, 2);
    assert_eq!(chosen.selected, Some(latest));
    assert_eq!(chosen.previous, None);
    let initial_snapshot = profiles
        .prepare_free_snapshot(2, BUCKET, latest)
        .await
        .unwrap();
    assert_eq!(initial_snapshot.review_revision(), 2);
    assert_eq!(initial_snapshot.generation(), latest);
    assert_eq!(initial_snapshot.bucket(), BUCKET);
    let prepared = profiles
        .prepare_reviewed_generation(2, BUCKET, latest)
        .await
        .unwrap();
    assert_eq!(prepared.bucket(), BUCKET);
    assert_eq!(prepared.revision(), latest);
    assert!(prepared.access_key_id() == "CI_TEST_ACCESS_0000");
    assert!(prepared.secret_access_key() == "CI_TEST_SECRET_000000000000");
    assert!(matches!(
        profiles.prepare_reviewed_generation(2, BUCKET, older).await,
        Err(SelectionError::Conflict)
    ));
    assert!(matches!(
        profiles
            .prepare_reviewed_generation(2, "other-bucket", latest)
            .await,
        Err(SelectionError::Conflict)
    ));

    // New credential save does not alter the independently reviewed pointer.
    let access = "CI_TEST_ACCESS_0000";
    let secret = "CI_TEST_SELECTION_ROTATION_0001";
    let hash = accounts
        .password_hash_for_user(actor)
        .await
        .unwrap()
        .unwrap();
    let verified = verify_password_for_step_up(PASSWORD, &hash).unwrap();
    let save_proof = accounts
        .issue_administrator_s3_step_up(
            actor,
            &session,
            &verified,
            &connection_intent_digest(BUCKET, access, secret),
        )
        .await
        .unwrap();
    profiles
        .save_verified(&session, &save_proof, BUCKET, access, secret)
        .await
        .unwrap();
    assert_eq!(profiles.selection_state().await.unwrap(), chosen);
    let newest = profiles
        .load_verified_candidate(BUCKET)
        .await
        .unwrap()
        .revision();
    let still_reviewed = profiles
        .prepare_reviewed_generation(2, BUCKET, latest)
        .await
        .unwrap();
    assert!(still_reviewed.secret_access_key() == prepared.secret_access_key());
    assert!(matches!(
        profiles
            .prepare_reviewed_generation(2, BUCKET, newest)
            .await,
        Err(SelectionError::Conflict)
    ));
    let rotate = intent(SelectionAction::Select, 2, newest);
    let token = proof(accounts, actor, &session, &rotate).await;
    let rotated = profiles
        .review_generation(&session, &token, &rotate)
        .await
        .unwrap();
    assert_eq!(rotated.revision, 3);
    assert_eq!(rotated.selected, Some(newest));
    assert_eq!(rotated.previous, Some(latest));
    assert!(matches!(
        profiles
            .prepare_reviewed_generation(2, BUCKET, latest)
            .await,
        Err(SelectionError::Conflict)
    ));
    let current = profiles
        .prepare_reviewed_generation(3, BUCKET, newest)
        .await
        .unwrap();
    assert!(current.secret_access_key() == secret);
    let rotated_snapshot = profiles
        .prepare_free_snapshot(3, BUCKET, newest)
        .await
        .unwrap();
    assert_eq!(rotated_snapshot.review_revision(), 3);
    assert_eq!(rotated_snapshot.generation(), newest);
    assert_eq!(rotated_snapshot.bucket(), initial_snapshot.bucket());
    assert_eq!(initial_snapshot.generation(), latest);
    assert!(matches!(
        profiles.prepare_free_snapshot(2, BUCKET, latest).await,
        Err(SelectionError::Conflict)
    ));
    assert_eq!(
        profiles.review_generation(&session, &token, &rotate).await,
        Err(SelectionError::Profile(AdminS3Error::StepUpRequired))
    );

    let wrong = intent(SelectionAction::Rollback, 3, older);
    let token = proof(accounts, actor, &session, &wrong).await;
    assert_eq!(
        profiles.review_generation(&session, &token, &wrong).await,
        Err(SelectionError::Conflict)
    );
    let rollback = intent(SelectionAction::Rollback, 3, latest);
    let token = proof(accounts, actor, &session, &rollback).await;
    pg(
        db,
        &format!("UPDATE account_roles SET is_active=false WHERE user_id={actor} AND role='administrator'"),
    );
    assert_eq!(
        profiles
            .review_generation(&session, &token, &rollback)
            .await,
        Err(SelectionError::Profile(AdminS3Error::Forbidden))
    );
    pg(
        db,
        &format!("UPDATE account_roles SET is_active=true WHERE user_id={actor} AND role='administrator'"),
    );
    let token = proof(accounts, actor, &session, &rollback).await;
    let restored = profiles
        .review_generation(&session, &token, &rollback)
        .await
        .unwrap();
    assert_eq!(restored.revision, 4);
    assert_eq!(restored.selected, Some(latest));
    assert_eq!(restored.previous, Some(newest));
    assert_eq!(profiles.selection_state().await.unwrap(), restored);
    assert_eq!(
        pg(db, "SELECT count(*) FROM admin_s3_generation_selections"),
        "3"
    );
    assert_eq!(
        pg(db, "SELECT count(*) FROM admin_s3_profiles WHERE active"),
        "0"
    );
    assert_eq!(
        profiles
            .load_verified_candidate(BUCKET)
            .await
            .unwrap()
            .revision(),
        newest
    );
    let rollback_prepared = profiles
        .prepare_reviewed_generation(4, BUCKET, latest)
        .await
        .unwrap();
    assert!(rollback_prepared.secret_access_key() == prepared.secret_access_key());
    assert!(matches!(
        profiles
            .prepare_reviewed_generation(3, BUCKET, newest)
            .await,
        Err(SelectionError::Conflict)
    ));
    assert!(matches!(
        profiles
            .prepare_reviewed_generation(4, BUCKET, newest)
            .await,
        Err(SelectionError::Conflict)
    ));
    let restored_snapshot = profiles
        .prepare_free_snapshot(4, BUCKET, latest)
        .await
        .unwrap();
    assert_eq!(restored_snapshot.review_revision(), 4);
    assert_eq!(
        restored_snapshot.generation(),
        initial_snapshot.generation()
    );
    assert_eq!(rotated_snapshot.generation(), newest);
    assert!(matches!(
        profiles.prepare_free_snapshot(4, BUCKET, newest).await,
        Err(SelectionError::Conflict)
    ));
    activation::check_durable_free_activation(
        db, accounts, profiles, actor, session, latest, newest,
    )
    .await;
    println!("S3_ADMIN_FREE_SNAPSHOT_PG_OK");
    println!("S3_ADMIN_REVIEWED_PREPARATION_OK");
    println!("S3_ADMIN_STOPPED_SELECTION_CAS_OK");
}
