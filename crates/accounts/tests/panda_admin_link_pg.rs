//! F56: real password proof issuer and concurrent test-only enrollment.
use tor_accounts::{
    repositories::{step_up::StepUpIssueError, PgAccounts},
    services::security::{hash_password, session_token_digest, verify_password_for_step_up},
};

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn admin_test_link_consumes_fresh_password_proof_exactly_once() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.ends_with("/tor_ci") && url.contains("127.0.0.1"));
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    let accounts = PgAccounts::from_pool(pool.clone());
    let bot = 10511_i64;
    let telegram = 5101_i64;
    let password = "DisposablePandaLinkFixture2027";
    let hash = hash_password(password).unwrap();
    let wrong_hash = hash_password("OtherFixturePassword2027").unwrap();
    let session = session_token_digest("panda-admin-real-step-up-session");
    let other_session = session_token_digest("panda-admin-real-step-up-other-session");
    let challenge_digest = session_token_digest("panda-admin-real-step-up-challenge");
    let actor: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES('panda-admin-real-step-up@example.invalid','Panda fixture',$1) RETURNING id",
    )
    .bind(&hash)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO account_roles(user_id,role,is_active) VALUES($1,'administrator',true)",
    )
    .bind(actor)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO sessions(user_id,token_hash,expires_at)
         VALUES($1,$2,now()+interval '1 hour'),($1,$3,now()+interval '1 hour')",
    )
    .bind(actor)
    .bind(session.as_slice())
    .bind(other_session.as_slice())
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO panda_poll_streams(bot_id,profile,stage,enabled) VALUES($1,'admin','test',true)",
    )
    .bind(bot)
    .execute(&pool)
    .await
    .unwrap();
    let challenge: String =
        sqlx::query_scalar("SELECT public.panda_admin_test_issue_link($1,$2,$3)::text")
            .bind(bot)
            .bind(challenge_digest.as_slice())
            .bind(session.as_slice())
            .fetch_one(&pool)
            .await
            .unwrap();
    let attached: String =
        sqlx::query_scalar("SELECT public.panda_admin_test_attach_link($1,$2,$3,$3)::text")
            .bind(bot)
            .bind(challenge_digest.as_slice())
            .bind(telegram)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(challenge, attached);
    let confirmed: bool =
        sqlx::query_scalar("SELECT public.panda_admin_test_confirm_bot($1::text::uuid,$2,$3,$3)")
            .bind(&challenge)
            .bind(bot)
            .bind(telegram)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(confirmed);

    assert!(verify_password_for_step_up("incorrect", &hash).is_none());
    let foreign = verify_password_for_step_up("OtherFixturePassword2027", &wrong_hash).unwrap();
    assert_eq!(
        accounts
            .issue_panda_admin_test_link_step_up(
                actor, &session, &foreign, bot, &challenge, telegram,
            )
            .await,
        Err(StepUpIssueError::StepUpRequired)
    );
    let verified = verify_password_for_step_up(password, &hash).unwrap();
    assert_eq!(
        accounts
            .issue_panda_admin_test_link_step_up(
                actor,
                &other_session,
                &verified,
                bot,
                &challenge,
                telegram,
            )
            .await,
        Err(StepUpIssueError::StepUpRequired)
    );
    assert_eq!(
        accounts
            .issue_panda_admin_test_link_step_up(
                actor,
                &session,
                &verified,
                bot,
                &challenge,
                telegram + 1,
            )
            .await,
        Err(StepUpIssueError::Forbidden)
    );
    let proof = accounts
        .issue_panda_admin_test_link_step_up(actor, &session, &verified, bot, &challenge, telegram)
        .await
        .unwrap();
    let (a, b) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        tokio::join!(
            accounts.confirm_panda_admin_test_link(&session, &proof, bot, &challenge, telegram),
            accounts.confirm_panda_admin_test_link(&session, &proof, bot, &challenge, telegram),
        )
    })
    .await
    .unwrap();
    let a = a.unwrap();
    let b = b.unwrap();
    assert_ne!(a.is_some(), b.is_some());
    let binding = a.or(b).unwrap();
    assert_eq!(
        accounts
            .confirm_panda_admin_test_link(&session, &proof, bot, &challenge, telegram)
            .await
            .unwrap(),
        None
    );
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM panda_bot_contacts WHERE binding_id=$1 AND bot_id=$2",
    )
    .bind(binding)
    .bind(bot)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 1);
    // Keep cleanup local to this synthetic fixture; no real identities.
    let mut tx = pool.begin().await.unwrap();
    for (query, value) in [
        ("DELETE FROM panda_link_challenges WHERE user_id=$1", actor),
        ("DELETE FROM panda_identity_bindings WHERE id=$1", binding),
        ("DELETE FROM panda_poll_streams WHERE bot_id=$1", bot),
        ("DELETE FROM sessions WHERE user_id=$1", actor),
        ("DELETE FROM account_roles WHERE user_id=$1", actor),
        ("DELETE FROM users WHERE id=$1", actor),
    ] {
        sqlx::query(query)
            .bind(value)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
}
