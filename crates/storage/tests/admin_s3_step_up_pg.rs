//! AUTH-06b: real PostgreSQL proof consumption; no external S3 or real keys.
#![cfg(feature = "pg")]

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};
use tor_contracts::auth::S3_CONNECTION_STEP_UP_SCOPE;
use tor_storage::repositories::admin_s3_profiles::{
    connection_intent_digest, AdminS3Error, PgAdminS3Profiles,
};

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL and synthetic encryption key"]
async fn auth_06_s3_connection_proof_consumed_atomically_and_only_once() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.ends_with("/tor_ci") && url.contains("127.0.0.1"));
    assert_eq!(
        std::env::var("TOR_S3_ADMIN_MASTER_KEY").as_deref(),
        Ok("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")
    );
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    let profiles = PgAdminS3Profiles::new(pool.clone());
    let active_admins_before: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM account_roles WHERE role='administrator' AND is_active",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let actor: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES($1,'S3 step-up fixture','$argon2id$fixture') RETURNING id",
    )
    .bind(format!("s3-step-up-{nonce}@example.invalid"))
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO account_roles(user_id,role,is_active)
         VALUES($1,'administrator',TRUE)",
    )
    .bind(actor)
    .execute(&pool)
    .await
    .unwrap();
    let digest: [u8; 32] = Sha256::digest(format!("s3-session-{nonce}").as_bytes()).into();
    let token = URL_SAFE_NO_PAD.encode(Sha256::digest(format!("s3-proof-{nonce}").as_bytes()));
    let proof_hash = Sha256::digest(token.as_bytes());
    let bucket = "ci-disposable";
    let access = "CI_TEST_ACCESS_0000";
    let secret = "CI_TEST_SECRET_000000000000";
    let intent = connection_intent_digest(bucket, access, secret);
    sqlx::query(
        "INSERT INTO sessions(user_id,token_hash,expires_at)
         VALUES($1,$2,now()+INTERVAL '1 hour')",
    )
    .bind(actor)
    .bind(digest.as_slice())
    .execute(&pool)
    .await
    .unwrap();

    async fn audit_count(pool: &sqlx::PgPool, actor: i64) -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM admin_s3_profile_audit WHERE performed_by_user_id=$1",
        )
        .bind(actor)
        .fetch_one(pool)
        .await
        .unwrap()
    }

    assert_eq!(
        profiles
            .save_verified(&digest, &token, bucket, access, secret)
            .await,
        Err(AdminS3Error::StepUpRequired)
    );
    assert_eq!(audit_count(&pool, actor).await, 0);
    // Explicit isolated fixture represents a proof minted by A. A's real
    // issuer, password checks and scope preservation are tested separately.
    sqlx::query(
        "UPDATE sessions SET step_up_proof_hash=$2,step_up_scope=$3,
           step_up_resource_id=1,step_up_revision=1,step_up_payload_digest=$4,
           step_up_issued_at=now(),step_up_expires_at=now()+INTERVAL '5 minutes'
         WHERE token_hash=$1",
    )
    .bind(digest.as_slice())
    .bind(proof_hash.as_slice())
    .bind(S3_CONNECTION_STEP_UP_SCOPE)
    .bind(intent.as_slice())
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        profiles
            .save_verified(&digest, &token, "different-bucket", access, secret)
            .await,
        Err(AdminS3Error::StepUpRequired)
    );
    assert_eq!(
        profiles
            .save_verified(&digest, &token, bucket, access, "another-secret-0000000000")
            .await,
        Err(AdminS3Error::StepUpRequired)
    );
    assert_eq!(audit_count(&pool, actor).await, 0);
    profiles
        .save_verified(&digest, &token, bucket, access, secret)
        .await
        .unwrap();
    assert_eq!(audit_count(&pool, actor).await, 1);
    let initial: Vec<u8> = sqlx::query_scalar(
        "SELECT g.nonce FROM admin_s3_profile_generations g
         JOIN admin_s3_profiles p ON p.nonce=g.nonce AND p.bucket=g.bucket
          AND p.ciphertext=g.ciphertext AND p.verified_at=g.verified_at
          AND p.updated_by_user_id=g.updated_by_user_id
         WHERE p.id=1 AND NOT p.active AND g.updated_by_user_id=$1",
    )
    .bind(actor)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(initial.len(), 12);
    for command in [
        "UPDATE admin_s3_profile_generations SET bucket=bucket",
        "DELETE FROM admin_s3_profile_generations",
        "TRUNCATE admin_s3_profile_generations",
    ] {
        let rejected = sqlx::query(command).execute(&pool).await.unwrap_err();
        let db_error = rejected.as_database_error().unwrap();
        let expected = if command.starts_with("TRUNCATE") {
            "42501"
        } else {
            "23514"
        };
        assert_eq!(db_error.code().as_deref(), Some(expected));
    }
    let saved = profiles.overview().await.unwrap().unwrap();
    assert_eq!(saved.bucket, bucket);
    assert!(!saved.active);
    assert_eq!(
        profiles
            .save_verified(&digest, &token, bucket, access, secret)
            .await,
        Err(AdminS3Error::StepUpRequired)
    );
    sqlx::query(
        "UPDATE sessions SET step_up_used_at=NULL,
           step_up_issued_at=now()-INTERVAL '6 minutes',
           step_up_expires_at=now()-INTERVAL '1 minute'
         WHERE token_hash=$1",
    )
    .bind(digest.as_slice())
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        profiles
            .save_verified(&digest, &token, bucket, access, secret)
            .await,
        Err(AdminS3Error::StepUpRequired)
    );
    sqlx::query(
        "UPDATE sessions SET step_up_issued_at=now(),
           step_up_expires_at=now()+INTERVAL '5 minutes'
         WHERE token_hash=$1",
    )
    .bind(digest.as_slice())
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE account_roles SET is_active=FALSE
         WHERE user_id=$1 AND role='administrator'",
    )
    .bind(actor)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        profiles
            .save_verified(&digest, &token, bucket, access, secret)
            .await,
        Err(AdminS3Error::Forbidden)
    );
    assert_eq!(audit_count(&pool, actor).await, 1);
    assert_eq!(generation_count(&pool, actor).await, 1);
    sqlx::query(
        "UPDATE account_roles SET is_active=TRUE
         WHERE user_id=$1 AND role='administrator'",
    )
    .bind(actor)
    .execute(&pool)
    .await
    .unwrap();
    concurrent_generation_saves(&pool, &profiles, actor, nonce, initial).await;
    assert_eq!(audit_count(&pool, actor).await, 3);
    // This fixture shares tor_ci with subsequent A authority tests. Revoke
    // only its synthetic administrator and sessions; preserve audit/history.
    let mut cleanup = pool.begin().await.unwrap();
    let role = sqlx::query(
        "UPDATE account_roles SET is_active=FALSE
         WHERE user_id=$1 AND role='administrator' AND is_active",
    )
    .bind(actor)
    .execute(&mut *cleanup)
    .await
    .unwrap();
    assert_eq!(role.rows_affected(), 1);
    let sessions = sqlx::query(
        "UPDATE sessions SET revoked_at=clock_timestamp()
         WHERE user_id=$1 AND revoked_at IS NULL",
    )
    .bind(actor)
    .execute(&mut *cleanup)
    .await
    .unwrap();
    assert_eq!(sessions.rows_affected(), 3);
    cleanup.commit().await.unwrap();
    let active_admins_after: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM account_roles WHERE role='administrator' AND is_active",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(active_admins_after, active_admins_before);
    assert_eq!(generation_count(&pool, actor).await, 3);
    assert_eq!(audit_count(&pool, actor).await, 3);
    println!("S3_ADMIN_IMMUTABLE_GENERATIONS_OK");
}

async fn generation_count(pool: &sqlx::PgPool, actor: i64) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM admin_s3_profile_generations WHERE updated_by_user_id=$1",
    )
    .bind(actor)
    .fetch_one(pool)
    .await
    .unwrap()
}

// The existing AUTH-06b fixture seeds only synthetic one-use proofs. Two
// different sessions of the same administrator race on the singleton.
async fn concurrent_generation_saves(
    pool: &sqlx::PgPool,
    profiles: &PgAdminS3Profiles,
    actor: i64,
    seed: u128,
    initial: Vec<u8>,
) {
    let bucket = "ci-disposable";
    let access = "CI_TEST_ACCESS_0000";
    let secrets = [
        "CI_TEST_ROTATED_SECRET_000001",
        "CI_TEST_ROTATED_SECRET_000002",
    ];
    let mut credentials = Vec::new();
    for (i, secret) in secrets.iter().enumerate() {
        let digest: [u8; 32] =
            Sha256::digest(format!("s3-rotation-session-{seed}-{i}").as_bytes()).into();
        let token = URL_SAFE_NO_PAD.encode(Sha256::digest(
            format!("s3-rotation-proof-{seed}-{i}").as_bytes(),
        ));
        let proof_hash = Sha256::digest(token.as_bytes());
        let intent = connection_intent_digest(bucket, access, secret);
        sqlx::query(
            "INSERT INTO sessions(user_id,token_hash,expires_at,step_up_proof_hash,
               step_up_scope,step_up_resource_id,step_up_revision,step_up_payload_digest,
               step_up_issued_at,step_up_expires_at)
             VALUES($1,$2,now()+INTERVAL '1 hour',$3,$4,1,1,$5,now(),now()+INTERVAL '5 minutes')",
        )
        .bind(actor)
        .bind(digest.as_slice())
        .bind(proof_hash.as_slice())
        .bind(S3_CONNECTION_STEP_UP_SCOPE)
        .bind(intent.as_slice())
        .execute(pool)
        .await
        .unwrap();
        credentials.push((digest, token));
    }
    let (a, b) = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        tokio::join!(
            profiles.save_verified(
                &credentials[0].0,
                &credentials[0].1,
                bucket,
                access,
                secrets[0]
            ),
            profiles.save_verified(
                &credentials[1].0,
                &credentials[1].1,
                bucket,
                access,
                secrets[1]
            )
        )
    })
    .await
    .expect("bounded concurrent generation saves");
    a.unwrap();
    b.unwrap();
    assert_eq!(generation_count(pool, actor).await, 3);
    let previous: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM admin_s3_profile_generations
         WHERE nonce=$1 AND updated_by_user_id=$2",
    )
    .bind(initial)
    .bind(actor)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(previous, 1);
    let current = profiles.load_verified_candidate(bucket).await.unwrap();
    assert!(secrets.contains(&current.secret_access_key()));
    let nonce = current.revision();
    let exact: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM admin_s3_profiles p JOIN admin_s3_profile_generations g
           ON p.nonce=g.nonce AND p.ciphertext=g.ciphertext AND p.bucket=g.bucket
          AND p.verified_at=g.verified_at AND p.updated_by_user_id=g.updated_by_user_id
         WHERE NOT p.active AND p.nonce=$1 AND g.updated_by_user_id=$2",
    )
    .bind(nonce.as_slice())
    .bind(actor)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(exact, 1);
    for (i, (digest, token)) in credentials.iter().enumerate() {
        assert_eq!(
            profiles
                .save_verified(digest, token, bucket, access, secrets[i])
                .await,
            Err(AdminS3Error::StepUpRequired)
        );
    }
    assert_eq!(generation_count(pool, actor).await, 3);
}
