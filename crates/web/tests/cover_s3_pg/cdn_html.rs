//! S025 real CDN HTML projection against disposable PostgreSQL and MinIO.
use super::{isolated_env, local_client, request, BOOK_ID, BUCKET, PUBLIC_BUCKET};
use axum::{body::to_bytes, http::StatusCode};
use std::{env, sync::Arc};
use tor_books::repositories::{cover_slots::PublicCoverKind, PgCatalog};
use tor_ingest::repositories::s3::S3CoverStore;
use tor_reading::repositories::PgReader;

const TEST: &str = "cdn_html::projection_child";
const FLAG: &str = "TOR_CDN_COVER_HTML_ENABLED";
const MODE: &str = "TOR_TEST_CDN_PROJECTION_MODE";
const CARD: &str = "TOR_TEST_CDN_EXPECTED_CARD";
const MAIN: &str = "TOR_TEST_CDN_EXPECTED_MAIN";

pub(super) async fn verify(public_urls: &[(PublicCoverKind, String)]) {
    // The parent has already seeded the real ledger and verified copied
    // objects. Reuse those exact identities, but isolate each flag value.
    let expected = |kind| {
        public_urls
            .iter()
            .find(|(published_kind, _)| *published_kind == kind)
            .map(|(_, url)| url.clone())
            .unwrap()
    };
    let card = expected(PublicCoverKind::Card);
    let main = expected(PublicCoverKind::Main);
    tokio::task::spawn_blocking(move || {
        isolated_env::run_child(
            TEST,
            &[(MODE, "off"), (CARD, &card), (MAIN, &main)],
            &[FLAG],
        );
        isolated_env::run_child(
            TEST,
            &[(MODE, "on"), (CARD, &card), (MAIN, &main), (FLAG, "1")],
            &[],
        );
    })
    .await
    .expect("both isolated CDN projections must execute");
}

#[tokio::test]
#[ignore = "private child of OBS-09 after real PG/MinIO fixture creation"]
async fn projection_child() {
    // A broad --ignored run also sees this private entry point. Only the
    // parent may select it, and the parent checks the execution marker.
    if !isolated_env::selected_child(TEST) {
        return;
    }
    let enabled = match env::var(MODE).as_deref() {
        Ok("off") => {
            assert_eq!(env::var_os(FLAG), None);
            false
        }
        Ok("on") => {
            assert_eq!(env::var(FLAG).as_deref(), Ok("1"));
            true
        }
        _ => panic!("missing explicit CDN projection mode"),
    };
    let url = env::var("TEST_DATABASE_URL").expect("isolated PostgreSQL URL");
    let parsed = reqwest::Url::parse(&url).expect("fixture PostgreSQL URL");
    assert!(matches!(parsed.host_str(), Some("127.0.0.1" | "localhost")));
    assert_eq!(parsed.path(), "/tor_ci");
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let publisher = S3CoverStore::new(local_client(), BUCKET.to_owned())
        .unwrap()
        .with_public_cdn(PUBLIC_BUCKET.to_owned(), "https://cdn.example".to_owned())
        .unwrap();
    let app = tor_web::router_with_postgres_reading_covers(
        catalog.clone(),
        PgReader::new(catalog.pool()),
        Arc::new(publisher),
    );
    let routes = [
        ("/", CARD, "card"),
        ("/catalog", CARD, "card"),
        ("/books/950", MAIN, "main"),
    ];
    for (path, expected, variant) in routes {
        let response = request(&app, path).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}: cover HTML");
        if enabled {
            if let Some(csp) = response.headers().get("content-security-policy") {
                let csp = csp.to_str().unwrap();
                assert!(
                    csp.contains("img-src 'self' https://cdn.example;"),
                    "{path}: allow only the verified image origin"
                );
                assert!(csp.contains("script-src 'none'"));
            }
        }
        let body = to_bytes(response.into_body(), 262_144).await.unwrap();
        let html = String::from_utf8_lossy(&body);
        let origin_src = format!("src=\"/covers/{BOOK_ID}/{variant}.webp\"");
        if enabled {
            let expected_url = env::var(expected).expect("parent verified CDN identity");
            assert!(
                html.contains(&format!("src=\"{expected_url}\"")),
                "{path}: current B-approved copied cover must use its immutable CDN URL"
            );
            assert!(
                !html.contains(&origin_src),
                "{path}: successful CDN projection must replace the old origin src"
            );
            assert!(!html.contains("staging/covers/"));
        } else {
            assert!(
                html.contains(&origin_src),
                "{path}: default-off CDN must preserve the approved origin cover"
            );
            assert!(!html.contains("https://cdn.example/public/covers/"));
        }
    }
}
