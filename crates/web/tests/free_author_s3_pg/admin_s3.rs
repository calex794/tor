//! S3-ADMIN HTTP acceptance: live roles, private form, CSRF and no external writes.
//! Deliberately never contact the fixed Yandex endpoint from CI.
use super::{pg, ORIGIN};
use reqwest::{Client, StatusCode};

#[path = "admin_s3/selection.rs"]
mod selection;

const ROUTE: &str = "/odmen/storage/s3";
const VALID_SHAPE: &str =
    "bucket=ci-disposable&access_key_id=CI_TEST_ACCESS_0000&secret_access_key=CI_TEST_SECRET_000000000000";
const PROFILE_COUNT_SQL: &str =
    "SELECT (SELECT count(*) FROM admin_s3_profiles) + (SELECT count(*) FROM admin_s3_profile_audit)";

fn endpoint() -> String {
    format!("{ORIGIN}{ROUTE}")
}

async fn get(client: &Client, cookie: &str) -> reqwest::Response {
    client
        .get(endpoint())
        .header("cookie", cookie)
        .send()
        .await
        .expect("local admin connection form")
}

async fn post(client: &Client, cookie: &str, origin: &str, body: &str) -> StatusCode {
    client
        .post(endpoint())
        .header("cookie", cookie)
        .header("origin", origin)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body.to_owned())
        .send()
        .await
        .expect("local admin connection POST")
        .status()
}

pub(super) async fn check_connection_form(
    client: &Client,
    db: &str,
    admin_session: &str,
    reader_session: &str,
    actor: i64,
) {
    let admin = format!("tor-dev-session={admin_session}");
    let reader = format!("tor-dev-session={reader_session}");
    let before = pg(db, PROFILE_COUNT_SQL);
    let denied_form = format!("{VALID_SHAPE}&csrf_token=invalid");
    assert_eq!(get(client, "").await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(get(client, &reader).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        post(client, "", ORIGIN, &denied_form).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        post(client, &reader, ORIGIN, &denied_form).await,
        StatusCode::FORBIDDEN
    );

    let menu = client
        .get(format!("{ORIGIN}/odmen"))
        .header("cookie", &admin)
        .send()
        .await
        .unwrap();
    assert_eq!(menu.status(), StatusCode::OK);
    assert!(menu.text().await.unwrap().contains(ROUTE));

    let form = get(client, &admin).await;
    assert_eq!(form.status(), StatusCode::OK);
    assert_eq!(form.headers()["cache-control"], "no-store");
    let csrf_cookie = form
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find_map(|value| {
            value
                .starts_with("tor-dev-csrf=")
                .then(|| value.split(';').next().unwrap().to_owned())
        })
        .expect("admin CSRF cookie");
    let html = form.text().await.unwrap();
    assert!(html.contains(&format!("action=\"{ROUTE}\"")));
    assert!(html.contains("type=\"password\" name=\"access_key_id\""));
    assert!(html.contains("type=\"password\" name=\"secret_access_key\""));
    assert!(html.contains("type=\"password\" name=\"current_password\""));
    assert!(!html.contains("CI_TEST_SECRET_000000000000"));
    let csrf = html
        .split("name=\"csrf_token\" value=\"")
        .nth(1)
        .and_then(|tail| tail.split('"').next())
        .expect("admin CSRF hidden input");
    let cookies = format!("{admin}; {csrf_cookie}");
    super::enot_visual_capture::capture_existing(&cookies, &[(ROUTE, ROUTE)]).await;
    let payload = format!("{VALID_SHAPE}&csrf_token={csrf}");
    // Every POST below is rejected before the network call.
    assert_eq!(
        post(client, &admin, ORIGIN, &payload).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        post(client, &cookies, "https://invalid.example", &payload).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        post(client, &cookies, ORIGIN, &denied_form).await,
        StatusCode::FORBIDDEN
    );
    let invalid_bucket = payload.replace("bucket=ci-disposable", "bucket=ab");
    assert_eq!(
        post(client, &cookies, ORIGIN, &invalid_bucket).await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        post(client, &cookies, ORIGIN, &payload).await,
        StatusCode::UNAUTHORIZED,
        "valid administrator cookie and CSRF alone cannot save S3 credentials"
    );
    let wrong_password = format!("{payload}&current_password=wrong-password");
    assert_eq!(
        post(client, &cookies, ORIGIN, &wrong_password).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        pg(db, PROFILE_COUNT_SQL),
        before,
        "rejected connection forms must not create a profile or audit write"
    );
    check_candidate_roundtrip(db, admin_session, client, &admin, actor).await;
}

/// Isolated PG fixture: issue the real password-bound proof, then invoke the
/// repository directly. Never pretend that an external HeadBucket succeeded.
async fn check_candidate_roundtrip(
    db: &str,
    admin_session: &str,
    client: &Client,
    cookie: &str,
    actor: i64,
) {
    use tor_accounts::{
        repositories::PgAccounts,
        services::security::{session_token_digest, verify_password_for_step_up},
    };
    use tor_books::repositories::PgCatalog;
    use tor_storage::repositories::admin_s3_profiles::{
        connection_intent_digest, AdminS3Error, PgAdminS3Profiles,
    };

    assert_eq!(
        std::env::var("TOR_S3_ADMIN_MASTER_KEY").as_deref(),
        Ok("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")
    );
    let catalog = PgCatalog::connect(db).await.unwrap();
    let accounts = PgAccounts::from_pool(catalog.pool().clone());
    let profiles = PgAdminS3Profiles::new(catalog.pool().clone());
    let digest = session_token_digest(admin_session);
    let bucket = "ci-s3-candidate";
    let access = "CI_TEST_ACCESS_0000";
    let secret = "CI_TEST_SECRET_000000000000";
    let hash = accounts
        .password_hash_for_user(actor)
        .await
        .unwrap()
        .unwrap();
    let verified = verify_password_for_step_up("isolated-free-s3-password", &hash).unwrap();
    let intent = connection_intent_digest(bucket, access, secret);
    let proof = accounts
        .issue_administrator_s3_step_up(actor, &digest, &verified, &intent)
        .await
        .unwrap();
    profiles
        .save_verified(&digest, &proof, bucket, access, secret)
        .await
        .unwrap();
    assert_eq!(
        profiles
            .save_verified(&digest, &proof, bucket, access, secret)
            .await,
        Err(AdminS3Error::StepUpRequired)
    );
    let prepared = profiles.load_verified_candidate(bucket).await.unwrap();
    assert_eq!(prepared.bucket(), bucket);
    assert!(prepared.access_key_id() == access);
    assert!(prepared.secret_access_key() == secret);
    assert!(profiles
        .load_verified_candidate("other-bucket")
        .await
        .is_err());
    assert_eq!(
        pg(
            db,
            "SELECT count(*) FROM admin_s3_profiles WHERE encryption_version=2 AND NOT active"
        ),
        "1"
    );
    let page = get(client, cookie).await.text().await.unwrap();
    assert!(page.contains(bucket));
    assert!(!page.contains(access));
    assert!(!page.contains(secret));

    pg(
        db,
        "UPDATE admin_s3_profiles SET bucket='ci-substituted-bucket'",
    );
    assert!(profiles
        .load_verified_candidate("ci-substituted-bucket")
        .await
        .is_err());
    pg(
        db,
        "UPDATE admin_s3_profiles SET bucket='ci-s3-candidate',encryption_version=1",
    );
    assert!(profiles.load_verified_candidate(bucket).await.is_err());
    let verified = verify_password_for_step_up("isolated-free-s3-password", &hash).unwrap();
    let next_proof = accounts
        .issue_administrator_s3_step_up(actor, &digest, &verified, &intent)
        .await
        .unwrap();
    profiles
        .save_verified(&digest, &next_proof, bucket, access, secret)
        .await
        .unwrap();
    let rotated = profiles.load_verified_candidate(bucket).await.unwrap();
    assert_ne!(prepared.revision(), rotated.revision());
    assert_eq!(
        pg(
            db,
            "SELECT count(*) FROM admin_s3_profile_generations WHERE bucket='ci-s3-candidate'"
        ),
        "2"
    );
    assert_eq!(
        pg(db, "SELECT count(*) FROM admin_s3_profiles WHERE active"),
        "0"
    );
    let unknown = [0_u8; 32];
    assert_eq!(
        profiles
            .save_verified(&unknown, &next_proof, bucket, access, secret)
            .await,
        Err(AdminS3Error::Forbidden)
    );
    selection::check_stopped_selection(
        db,
        &accounts,
        &profiles,
        actor,
        digest,
        prepared.revision(),
        rotated.revision(),
    )
    .await;
    println!("S3_ADMIN_CANDIDATE_ROUNDTRIP_OK");
}

pub(super) async fn check_revoked(client: &Client, session: &str) {
    let cookie = format!("tor-dev-session={session}");
    let body = format!("{VALID_SHAPE}&csrf_token=invalid");
    assert_eq!(get(client, &cookie).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        post(client, &cookie, ORIGIN, &body).await,
        StatusCode::FORBIDDEN
    );
}
