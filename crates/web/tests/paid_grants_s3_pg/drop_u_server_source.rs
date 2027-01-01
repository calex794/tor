//! Real PG/MinIO proof for the server-only encrypted FREE reader source.
//! The only policy exception is for one disposable CI book; no runtime
//! activation, migration change or production database access.
use super::*;
use tor_contracts::paid_delivery::VerifiedChapterSourcePort;
use tor_reading::services::paid_delivery::read_current_encrypted_free_source;

#[path = "../support/state02_pending.rs"]
mod state02_pending;

pub(super) async fn verify(
    url: &str,
    book: i64,
    pinned: ChapterVersionRef,
    authority: &PgFreeS3Ref,
    store: &dyn VerifiedChapterSourcePort,
    http: (&Router, &str),
    legacy_store: &S3FreeChapterStore,
) {
    let (app, token) = http;
    let digest = session_token_digest(token);
    let chapter = pinned.chapter_id.get();
    let version = pinned.version_id.get();
    let path = format!("/api/v1/chapters/{chapter}/free-grant?format=source");
    let cipher = format!("/api/v1/chapters/{chapter}/free-cipher-grant?version_id={version}");
    let page = format!("/reader/{chapter}");
    let source = |session| read_current_encrypted_free_source(authority, store, pinned, session);
    assert_eq!(source(None).await.unwrap().as_deref(), Some(TEXT_V2));
    let open = private_get(app, &path, None).await;
    assert_source(open, version, TEXT_V2).await;
    assert_eq!(
        read_current_encrypted_free_source(
            authority,
            store,
            ChapterVersionRef {
                chapter_id: pinned.chapter_id,
                version_id: PositiveId::new(pinned.version_id.get() + 1).unwrap(),
            },
            None,
        )
        .await
        .unwrap_err(),
        DeliveryError::Conflict
    );
    let identity = authority
        .current_encrypted_free(pinned.chapter_id, None)
        .await
        .unwrap()
        .unwrap();
    let mut wrong_hash = identity.plaintext_sha256;
    wrong_hash[0] ^= 1;
    assert_eq!(
        store
            .read_verified_chapter(pinned, &identity.encrypted, &wrong_hash)
            .await
            .unwrap_err(),
        DeliveryError::Invalid
    );
    fixture_policy_fence(Some(book));
    pg(
        url,
        &format!(
            "UPDATE books SET guest_read_mode='login_preview',
             guest_open_through_chapter_no=0,guest_policy_revision=guest_policy_revision+1
             WHERE id={book}"
        ),
    );
    assert_eq!(source(None).await.unwrap(), None);
    let authorized = authority
        .current_encrypted_free(pinned.chapter_id, Some(&digest))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(authorized.access, CurrentFreeAccess::Restricted);
    assert_eq!(authorized.pinned, pinned);
    assert_eq!(authorized.encrypted, identity.encrypted);
    assert_eq!(
        source(Some(&digest)).await.unwrap().as_deref(),
        Some(TEXT_V2)
    );
    assert_eq!(source(Some(&[0; 32])).await.unwrap(), None);
    assert_eq!(
        private_get(app, &path, None).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        private_get(app, &cipher, Some(token)).await.status(),
        StatusCode::NOT_FOUND
    );
    let shell = private_get(app, &page, Some(token)).await;
    assert_eq!(shell.status(), StatusCode::OK);
    let csp = shell.headers()["content-security-policy"].to_str().unwrap();
    assert!(csp.contains("connect-src 'self';"));
    assert!(!csp.contains(ENDPOINT));
    let html = html_body(shell).await;
    assert!(html.contains("data-free-same-origin=\"1\""));
    assert!(!html.contains("data-free-pack-reader=\"1\""));
    assert!(!html.contains("data-free-cipher-origin="));
    assert!(html.contains("free-grant?format=source"));
    assert!(!html.contains(TEXT_V2));
    assert_source(private_get(app, &path, Some(token)).await, version, TEXT_V2).await;
    let range = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(&path)
                .header(header::COOKIE, format!("tor-dev-session={token}"))
                .header(header::RANGE, "bytes=0-5")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(range.status(), StatusCode::BAD_REQUEST);
    super::guest_prefix::verify(url, book, pinned, store, legacy_store, app).await;
    assert_eq!(source(None).await.unwrap(), None);
    assert_eq!(
        private_get(app, &path, None).await.status(),
        StatusCode::NOT_FOUND
    );
    pg(
        url,
        &format!("UPDATE books SET admin_hold=true WHERE id={book}"),
    );
    assert_eq!(source(Some(&digest)).await.unwrap(), None);
    assert_eq!(
        private_get(app, &path, Some(token)).await.status(),
        StatusCode::NOT_FOUND
    );
    pg(
        url,
        &format!(
            "UPDATE books SET admin_hold=false,guest_read_mode='open',
             guest_policy_revision=guest_policy_revision+1 WHERE id={book}"
        ),
    );
    fixture_policy_fence(None);
    assert_eq!(source(None).await.unwrap().as_deref(), Some(TEXT_V2));

    let sql = |statement: &str| pg(url, statement);
    let revision = state02_pending::enter(sql, book);
    assert_eq!(source(None).await.unwrap(), None);
    assert_eq!(source(Some(&[0; 32])).await.unwrap(), None);
    let pending = authority
        .current_encrypted_free(pinned.chapter_id, Some(&digest))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pending.access, CurrentFreeAccess::Restricted);
    assert_eq!(pending.encrypted, identity.encrypted);
    assert_eq!(
        private_get(app, &cipher, Some(token)).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        private_get(app, &path, None).await.status(),
        StatusCode::NOT_FOUND
    );
    let pending_shell = private_get(app, &page, Some(token)).await;
    assert_eq!(pending_shell.status(), StatusCode::OK);
    let csp = pending_shell.headers()["content-security-policy"]
        .to_str()
        .unwrap();
    assert!(csp.contains("connect-src 'self';"));
    assert!(!csp.contains(ENDPOINT));
    let html = html_body(pending_shell).await;
    assert!(html.contains("data-free-same-origin=\"1\""));
    assert!(!html.contains(TEXT_V2));
    assert_source(private_get(app, &path, Some(token)).await, version, TEXT_V2).await;
    state02_pending::withdraw(sql, book, revision);
    assert_eq!(source(None).await.unwrap().as_deref(), Some(TEXT_V2));
    println!("DROP_U_SERVER_VERIFIED_SOURCE_RESTRICTED_SESSION_NO_GUEST_FULL_TEXT_OK");
    println!("DROP_U_RESTRICTED_EXISTING_SOURCE_HTTP_SAME_ORIGIN_OK");
}

async fn assert_source(response: Response, version: i64, body: &str) {
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        response.headers()["x-tor-free-version-id"]
            .to_str()
            .unwrap(),
        version.to_string()
    );
    assert_eq!(
        response.headers()["x-tor-free-size"].to_str().unwrap(),
        body.len().to_string()
    );
    assert_eq!(
        response.headers()["x-tor-free-sha256"].to_str().unwrap(),
        hex::encode(tor_storage::services::crypto::sha256_bytes(body.as_bytes()))
    );
    assert_eq!(html_body(response).await, body);
}

pub(in super::super) fn fixture_policy_fence(book: Option<i64>) {
    assert_eq!(env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    let migrator = env::var("MIGRATOR_URL").expect("disposable CI migrator");
    assert!(
        migrator.starts_with("postgresql://tor_migrator:")
            && migrator.ends_with("@127.0.0.1:5432/tor_ci")
    );
    let condition = match book {
        Some(id) => format!("guest_read_mode='open' OR id={id}"),
        None => "guest_read_mode='open'".to_owned(),
    };
    let output = Command::new("psql")
        .args(["-X", "-q", "-v", "ON_ERROR_STOP=1", "--dbname", &migrator])
        .arg("--command")
        .arg(format!(
            "BEGIN; SET LOCAL lock_timeout='5s';
             ALTER TABLE books DROP CONSTRAINT books_guest_read_rollout_closed,
               ADD CONSTRAINT books_guest_read_rollout_closed CHECK ({condition});
             COMMIT;"
        ))
        .output()
        .unwrap();
    assert!(output.status.success(), "isolated one-book fixture fence");
}
