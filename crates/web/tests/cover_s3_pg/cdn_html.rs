//! S025 real CDN HTML projection against disposable PostgreSQL and MinIO.
use super::{isolated_env, local_client, request, BOOK_ID, BUCKET};
use axum::{body::to_bytes, http::StatusCode};
use std::sync::Arc;
use tor_books::repositories::{cover_slots::PublicCoverKind, PgCatalog};
use tor_ingest::repositories::s3::S3CoverStore;
use tor_reading::repositories::PgReader;

const TEST: &str = "obs09_private_s3_postgres_worker_http_and_tamper_denial";
const FLAG: &str = "TOR_CDN_COVER_HTML_ENABLED";
const PHASE: &str = "TOR_TEST_CDN_HTML_PHASE";
const CARD: &str = "TOR_TEST_CDN_HTML_CARD";
const MAIN: &str = "TOR_TEST_CDN_HTML_MAIN";

pub(super) fn verify(public_urls: &[(PublicCoverKind, String)]) {
    // Reuse the already approved ledger rows and copied objects in both phases.
    isolated_env::run_in_child_with_env(
        TEST,
        &[
            (PHASE, Some("legacy")),
            (FLAG, None),
            (CARD, None),
            (MAIN, None),
        ],
    );
    let url = |kind| {
        public_urls
            .iter()
            .find(|(k, _)| *k == kind)
            .unwrap()
            .1
            .as_str()
    };
    isolated_env::run_in_child_with_env(
        TEST,
        &[
            (PHASE, Some("enabled")),
            (FLAG, Some("1")),
            (CARD, Some(url(PublicCoverKind::Card))),
            (MAIN, Some(url(PublicCoverKind::Main))),
        ],
    );
}

pub(super) async fn run_phase_if_requested() -> bool {
    if !isolated_env::is_child(TEST) {
        return false;
    }
    let phase = std::env::var(PHASE).expect("CDN fixture phase");
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated PostgreSQL URL");
    assert!(url.contains("@127.0.0.1:5432/") && url.ends_with("/tor_ci"));
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let publisher = S3CoverStore::new(local_client(), BUCKET.to_owned())
        .unwrap()
        .with_public_cdn(
            "tor-public-cover-cdn-ci".to_owned(),
            "https://cdn.example".to_owned(),
        )
        .unwrap();
    let routes = [
        ("/", PublicCoverKind::Card, "card"),
        ("/catalog", PublicCoverKind::Card, "card"),
        ("/books/950", PublicCoverKind::Main, "main"),
    ];
    match phase.as_str() {
        "legacy" => {
            assert!(std::env::var_os(FLAG).is_none());
            let legacy_app = tor_web::router_with_postgres_reading_covers(
                catalog.clone(),
                PgReader::new(catalog.pool()),
                Arc::new(publisher.clone()),
            );
            for (path, _, variant) in routes {
                let response = request(&legacy_app, path).await;
                assert_eq!(response.status(), StatusCode::OK, "{path}: legacy HTML");
                let body = to_bytes(response.into_body(), 262_144).await.unwrap();
                let html = String::from_utf8_lossy(&body);
                let expected = format!("src=\"/covers/{BOOK_ID}/{variant}.webp\"");
                assert!(
                    html.contains(&expected),
                    "{path}: default-off CDN must preserve the approved origin cover"
                );
                assert!(!html.contains("https://cdn.example/public/covers/"));
            }
        }
        "enabled" => {
            assert_eq!(std::env::var(FLAG).as_deref(), Ok("1"));
            let public_urls = [
                (PublicCoverKind::Card, std::env::var(CARD).unwrap()),
                (PublicCoverKind::Main, std::env::var(MAIN).unwrap()),
            ];
            let enabled_app = tor_web::router_with_postgres_reading_covers(
                catalog.clone(),
                PgReader::new(catalog.pool()),
                Arc::new(publisher.clone()),
            );
            for (path, kind, variant) in routes {
                let expected_url = public_urls
                    .iter()
                    .find(|(published_kind, _)| *published_kind == kind)
                    .map(|(_, url)| url)
                    .unwrap();
                let response = request(&enabled_app, path).await;
                assert_eq!(response.status(), StatusCode::OK, "{path}: CDN HTML");
                if let Some(csp) = response.headers().get("content-security-policy") {
                    let csp = csp.to_str().unwrap();
                    assert!(
                        csp.contains("img-src 'self' https://cdn.example;"),
                        "{path}: allow only the verified image origin"
                    );
                    assert!(csp.contains("script-src 'none'"));
                }
                let body = to_bytes(response.into_body(), 262_144).await.unwrap();
                let html = String::from_utf8_lossy(&body);
                assert!(
                    html.contains(&format!("src=\"{expected_url}\"")),
                    "{path}: current B-approved copied cover must use its immutable CDN URL"
                );
                assert!(
                    !html.contains(&format!("src=\"/covers/{BOOK_ID}/{variant}.webp\"")),
                    "{path}: successful CDN projection must replace the old origin src"
                );
                assert!(!html.contains("staging/covers/"));
            }
        }
        _ => panic!("unknown CDN fixture phase"),
    }
    true
}
