//! Verify real approved WebP bytes through the administrator-only queue route.
use super::{pg_sql, BOOK_ID};
use crate::{digest, moderation_request};
use axum::{
    body::to_bytes,
    http::{header, StatusCode},
    Router,
};
use std::sync::Arc;
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, hash_password, session_token_digest},
};
use tor_books::repositories::{
    cover_slots::{PgCoverSlots, PublicCoverKind},
    PgCatalog,
};
use tor_ingest::repositories::s3::S3CoverStore;
use tor_reading::repositories::PgReader;

const ORIGIN: &str = "http://127.0.0.1:3098";

async fn get(app: &Router, path: &str, cookie: &str) -> axum::response::Response {
    moderation_request(app, "GET", path, cookie, ORIGIN, "").await
}

async fn assert_image(app: &Router, path: &str, cookie: &str, expected: &[u8; 32]) {
    let response = get(app, path, cookie).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/webp");
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(response.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert!(response.headers().get(header::LOCATION).is_none());
    let bytes = to_bytes(response.into_body(), 8 * 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(&digest(&bytes), expected);
}

pub(super) async fn verify(url: &str, catalog: &PgCatalog, store: S3CoverStore, request_id: i64) {
    let accounts = PgAccounts::from_pool(catalog.pool());
    let token = generate_session_token();
    let session = session_token_digest(&token);
    let account = accounts
        .register_with_session(
            &format!("obs09-admin-preview-{request_id}@example.invalid"),
            "Preview administrator",
            &hash_password("Obs09AdminPreview2026!").unwrap(),
            &session,
            std::num::NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let csrf = generate_session_token();
    let cookie = format!("tor-dev-session={token}; tor-dev-csrf={csrf}");
    let app = tor_web::router_with_postgres_reading_auth_cover_uploads(
        catalog.clone(),
        PgReader::new(catalog.pool()),
        accounts,
        false,
        ORIGIN.to_owned(),
        Arc::new(store),
    );
    let slots = PgCoverSlots::new(catalog.pool());
    let current = slots
        .public_variant(BOOK_ID, PublicCoverKind::Card)
        .await
        .unwrap()
        .unwrap();
    let replacement = format!("/odmen/moderation/cover-preview/replacement/{request_id}/1/1");
    assert_eq!(
        get(&app, &replacement, "").await.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        get(&app, &replacement, &cookie).await.status(),
        StatusCode::FORBIDDEN
    );
    pg_sql(
        url,
        &format!(
            "INSERT INTO account_roles(user_id,role,is_active)
             VALUES({account},'moderator',true)"
        ),
    )
    .await;
    assert_eq!(
        get(&app, &replacement, &cookie).await.status(),
        StatusCode::FORBIDDEN
    );
    pg_sql(
        url,
        &format!(
            "INSERT INTO account_roles(user_id,role,is_active)
             VALUES({account},'administrator',true)"
        ),
    )
    .await;
    assert_image(&app, &replacement, &cookie, &current.sha256).await;
    let visibility_revision: i64 = pg_sql(
        url,
        &format!("SELECT visibility_status_revision FROM books WHERE id={BOOK_ID}"),
    )
    .await
    .parse()
    .unwrap();
    let control = format!(
        "/odmen/moderation/cover-preview/control/{BOOK_ID}/{visibility_revision}/1"
    );
    assert_image(&app, &control, &cookie, &current.sha256).await;
    let registry = get(&app, "/moderation/books/control?q=950", &cookie).await;
    assert_eq!(registry.status(), StatusCode::OK);
    let registry_body = to_bytes(registry.into_body(), 262144).await.unwrap();
    let registry_html = String::from_utf8_lossy(&registry_body);
    assert!(registry_html.contains(&control));
    assert!(!registry_html.contains("staging/covers/"));
    let stale_control = format!(
        "/odmen/moderation/cover-preview/control/{BOOK_ID}/{}/1",
        visibility_revision + 1
    );
    assert_eq!(
        get(&app, &stale_control, &cookie).await.status(),
        StatusCode::NOT_FOUND
    );
    let queue = get(&app, "/moderation/covers?q=950", &cookie).await;
    assert_eq!(queue.status(), StatusCode::OK);
    let body = to_bytes(queue.into_body(), 262144).await.unwrap();
    let html = String::from_utf8_lossy(&body);
    assert!(html.contains(&replacement));
    assert!(html.contains(&format!("/moderation/covers/{request_id}/preview")));
    assert!(!html.contains("staging/covers/"));
    let stale = format!("/odmen/moderation/cover-preview/replacement/{request_id}/2/2");
    assert_eq!(
        get(&app, &stale, &cookie).await.status(),
        StatusCode::NOT_FOUND
    );

    // Disposable fixture only: create a real pending deletion revision and
    // restore the Book to its previous state at a newer lifecycle revision.
    let revision: i64 = pg_sql(
        url,
        &format!(
            "WITH previous AS (
                SELECT id,lifecycle_status,visibility,lifecycle_revision,owner_user_id
                FROM books WHERE id={BOOK_ID}
             ), changed AS (
                UPDATE books b SET lifecycle_status='pending_deletion',
                  lifecycle_revision=p.lifecycle_revision+1
                FROM previous p WHERE b.id=p.id RETURNING b.id,b.lifecycle_revision
             )
             INSERT INTO book_ordinary_deletion_requests
                (book_id,request_revision,owner_user_id,previous_lifecycle_status,previous_visibility)
             SELECT c.id,c.lifecycle_revision,p.owner_user_id,p.lifecycle_status,p.visibility
             FROM changed c JOIN previous p ON p.id=c.id
             RETURNING request_revision"
        ),
    )
    .await
    .parse()
    .unwrap();
    let deletion = format!("/odmen/moderation/cover-preview/deletion/{BOOK_ID}/{revision}/1");
    assert!(
        slots
            .public_variant(BOOK_ID, PublicCoverKind::Card)
            .await
            .unwrap()
            .is_none()
    );
    assert_image(&app, &deletion, &cookie, &current.sha256).await;
    assert_image(&app, &control, &cookie, &current.sha256).await;
    let queue = get(&app, "/moderation/books/deletions?q=950", &cookie).await;
    assert_eq!(queue.status(), StatusCode::OK);
    let body = to_bytes(queue.into_body(), 262144).await.unwrap();
    assert!(String::from_utf8_lossy(&body).contains(&deletion));
    pg_sql(
        url,
        &format!(
            "UPDATE books b SET lifecycle_status=r.previous_lifecycle_status,
                 lifecycle_revision=b.lifecycle_revision+1
             FROM book_ordinary_deletion_requests r
             WHERE b.id={BOOK_ID} AND r.book_id=b.id AND r.request_revision={revision}"
        ),
    )
    .await;
    assert_eq!(
        get(&app, &deletion, &cookie).await.status(),
        StatusCode::NOT_FOUND
    );
    pg_sql(
        url,
        &format!(
            "UPDATE account_roles SET is_active=false
             WHERE user_id={account} AND role='administrator'"
        ),
    )
    .await;
    assert_eq!(
        get(&app, &replacement, &cookie).await.status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(&app, &control, &cookie).await.status(),
        StatusCode::FORBIDDEN
    );
}
