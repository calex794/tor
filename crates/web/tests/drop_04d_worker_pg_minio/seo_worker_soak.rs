//! S060: actual managed PACK task with concurrent reader traffic.
//! Dedicated hosted 200k profile only. No provider egress or production DB.
use super::{pg, Fixture};
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use std::time::Duration;
use tokio::{task::JoinHandle, time::Instant};
use tor_accounts::repositories::PgAccounts;
use tor_books::{
    repositories::postgres::PgAuthoring,
    services::authoring::{save_chapter, SaveChapterRequest},
};
use tor_reading::repositories::PgReader;
use tor_search::{domain::seo_urls::TrustedSeoOrigin, PgSearch};
use tor_web::seo_http::chapter_runtime;
use tower::ServiceExt;

const PHASE_SECONDS: u64 = 300;

fn checkpoint(f: &Fixture, generation: i64) -> (i64, i64) {
    serde_json::from_str(&pg(
        &f.url,
        &format!(
            "SELECT json_build_array(after_chapter_id,
                (SELECT count(*) FROM seo_chapter_delivery_evidence WHERE render_generation={generation}))
             FROM seo_chapter_sweep_checkpoint WHERE render_generation={generation}"
        ),
    ))
    .unwrap()
}

fn start(f: &Fixture, origin: &TrustedSeoOrigin, generation: i64) -> JoinHandle<()> {
    chapter_runtime::start(
        PgSearch::new(f.catalog.pool()),
        PgReader::new(f.catalog.pool()),
        f.author(),
        origin.clone(),
        generation,
    )
}

async fn stop(task: JoinHandle<()>) {
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
}

async fn read_page(app: &Router, path: &str) -> u128 {
    let started = Instant::now();
    tokio::time::timeout(Duration::from_secs(8), async {
        let response = app
            .clone()
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 2_000_000).await.unwrap();
        assert!(!body.is_empty());
    })
    .await
    .expect("reader HTTP deadline");
    started.elapsed().as_micros()
}

fn p95(values: &mut [u128]) -> u128 {
    assert!(!values.is_empty());
    values.sort_unstable();
    values[(values.len() * 95).div_ceil(100) - 1]
}

struct Reads {
    count: usize,
    toc_p95_us: u128,
    http_p95_us: u128,
}

async fn reader_load(f: &Fixture, app: &Router, path: &str, seconds: u64) -> Reads {
    let reader = PgReader::new(f.catalog.pool());
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut toc = Vec::new();
    let mut http = Vec::new();
    while Instant::now() < deadline {
        let (left, right, elapsed) =
            tokio::join!(read_page(app, path), read_page(app, path), async {
                let started = Instant::now();
                let page = tokio::time::timeout(
                    Duration::from_secs(8),
                    reader.public_book_page(f.book as u64, 100, None),
                )
                .await
                .expect("TOC deadline")
                .unwrap()
                .unwrap();
                assert_eq!(page.chapters.len(), 100);
                started.elapsed().as_micros()
            });
        http.extend([left, right]);
        toc.push(elapsed);
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Reads {
        count: toc.len(),
        toc_p95_us: p95(&mut toc),
        http_p95_us: p95(&mut http),
    }
}

async fn publish_and_wait(f: &Fixture, book: i64, generation: i64, number: i32) -> u128 {
    tokio::time::sleep(Duration::from_secs(5)).await;
    let key = (if number == 2 { "R" } else { "S" }).repeat(43);
    let saved = PgAuthoring::new(f.catalog.pool())
        .create_published_free_chapter(
            f.actor,
            &save_chapter(SaveChapterRequest {
                book_id: book as u64,
                chapter_id: None,
                number,
                expected_revision: 0,
                title: "SEO managed soak publication",
                body: "A new publication during sustained concurrent reader traffic.",
                access: "free",
                price_amount: 0,
                command_key: &key,
            })
            .unwrap(),
        )
        .await
        .unwrap();
    let started = Instant::now();
    let id = saved.chapter_id;
    while started.elapsed() < Duration::from_secs(180) {
        if pg(
            &f.url,
            &format!(
                "SELECT count(*) FROM seo_chapter_delivery_evidence
                 WHERE render_generation={generation} AND chapter_id={id}"
            ),
        ) == "1"
        {
            return started.elapsed().as_micros().max(1);
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    panic!("new publication failed to receive proof during managed run");
}

pub(super) async fn check(
    f: &Fixture,
    first: u64,
    book: i64,
    generation: i64,
    origin: &TrustedSeoOrigin,
) {
    assert_eq!(
        std::env::var("TOR_SEO_SCALE_DISPOSABLE").as_deref(),
        Ok("1")
    );
    assert_eq!(
        std::env::var("TOR_DROP_LOAD_CHAPTERS").as_deref(),
        Ok("200000")
    );
    assert_eq!(std::env::var("TOR_INDEXNOW_ENABLED").as_deref(), Ok("0"));
    assert_eq!(
        std::env::var("TOR_INDEXNOW_SEND_ENABLED").as_deref(),
        Ok("0")
    );
    // Stronger admission than the ordinary ignored fixture: the connection
    // interruption must never run on a developer or production database.
    for (name, value) in [
        ("GITHUB_ACTIONS", "true"),
        ("RUNNER_ENVIRONMENT", "github-hosted"),
        ("GITHUB_REPOSITORY", "calex794/tor"),
        ("GITHUB_REF", "refs/heads/main"),
        (
            "GITHUB_WORKFLOW_REF",
            "calex794/tor/.github/workflows/tor-seo-capacity.yml@refs/heads/main",
        ),
        ("TOR_TEST_S3_ENDPOINT", "http://127.0.0.1:9000"),
    ] {
        assert_eq!(std::env::var(name).as_deref(), Ok(value));
    }
    assert_eq!(
        f.url,
        "postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_test"
    );
    let pool = f.catalog.pool();
    let app = tor_web::router_with_postgres_reading_auth_free_s3(
        f.catalog.clone(),
        PgReader::new(pool.clone()),
        PgAccounts::from_pool(pool),
        (true, "https://pandaolate.ru".to_owned()),
        None,
        f.author(),
    );
    let path = format!("/reader/{first}");
    let baseline = reader_load(f, &app, &path, 15).await;
    let before = checkpoint(f, generation);
    let started = Instant::now();
    let task = start(f, origin, generation);
    let (left, first_publication) = tokio::join!(
        reader_load(f, &app, &path, PHASE_SECONDS),
        publish_and_wait(f, book, generation, 2),
    );
    stop(task).await;
    let middle = checkpoint(f, generation);
    assert!(middle.0 > before.0 && middle.1 > before.1);

    // All clients are from this one disposable database. Kill connections,
    // not the server. No product table is edited to fake lease expiry.
    let killed: i64 = pg(
        &f.url,
        "SELECT count(*) FROM (
            SELECT pg_terminate_backend(pid) AS killed FROM pg_stat_activity
            WHERE datname=current_database() AND usename=current_user AND pid<>pg_backend_pid()
         ) connections WHERE killed",
    )
    .parse()
    .unwrap();
    assert!(killed > 0, "expected real connections to be interrupted");

    // The existing pool must reconnect. Any in-flight worker lease is
    // recovered through the real 60s expiry, not a synthetic clock change.
    let recovery = Instant::now();
    let mut ready = false;
    while recovery.elapsed() < Duration::from_secs(30) {
        let reader = PgReader::new(f.catalog.pool());
        if matches!(
            tokio::time::timeout(
                Duration::from_secs(5),
                reader.public_book_page(f.book as u64, 100, None),
            )
            .await,
            Ok(Ok(Some(_)))
        ) {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    assert!(ready, "pool did not reconnect");
    let reconnect_us = recovery.elapsed().as_micros().max(1);
    let task = start(f, origin, generation);
    let (right, second_publication) = tokio::join!(
        reader_load(f, &app, &path, PHASE_SECONDS),
        publish_and_wait(f, book, generation, 3),
    );
    stop(task).await;
    let end = checkpoint(f, generation);
    assert!(end.0 > middle.0 && end.1 > middle.1);
    assert!(
        left.count >= 30 && right.count >= 30,
        "reader load too sparse"
    );
    assert!(started.elapsed() >= Duration::from_secs(2 * PHASE_SECONDS));
    println!(
        "SEO_MANAGED_SOAK_PASS seconds=600 elapsed_us={} proofs={} reader_rounds={} \
         baseline_toc_p95_us={} before_toc_p95_us={} after_toc_p95_us={} \
         baseline_http_p95_us={} before_http_p95_us={} after_http_p95_us={} \
         publication_before_us={first_publication} publication_after_us={second_publication} \
         killed_connections={killed} reconnect_us={reconnect_us}",
        started.elapsed().as_micros(),
        end.1 - before.1,
        left.count + right.count,
        baseline.toc_p95_us,
        left.toc_p95_us,
        right.toc_p95_us,
        baseline.http_p95_us,
        left.http_p95_us,
        right.http_p95_us,
    );
}
