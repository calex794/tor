//! Real in-process HTTP on PG/MinIO with explicit isolated child configuration.
use super::{pg, Fixture};
use axum::{
    body::{to_bytes, Body},
    http::{header, HeaderMap, Method, Request, StatusCode},
    Router,
};
use tor_accounts::repositories::PgAccounts;
use tor_reading::repositories::PgReader;
use tor_web::chapter_import_worker::ChapterImportWorkerResult;
use tower::ServiceExt;

const GENERATION: i64 = i64::MAX - 1;
const TEST_ORIGIN: &str = "https://pandaolate.ru";

async fn send(
    app: &Router,
    method: Method,
    path: &str,
    agent: &str,
) -> (StatusCode, HeaderMap, String) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(path)
                .method(method)
                .header(header::HOST, "not-the-canonical.example")
                .header(header::USER_AGENT, agent)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = to_bytes(response.into_body(), 2_000_000).await.unwrap();
    (status, headers, String::from_utf8(bytes.to_vec()).unwrap())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "disposable PG18 and loopback MinIO only"]
async fn auth_read_seo_http_single_and_pack_share_live_map() {
    // Separate process: do not mutate global environment in parallel Rust
    // tests or enable chapter SEO for any unrelated acceptance fixture.
    if std::env::var("TOR_CHAPTER_SEO_HTTP_TEST_CHILD").as_deref() != Ok("1") {
        for (mode, legacy, ready) in [
            ("public", true, "0"),
            ("public", true, "1"),
            ("public-books", false, "0"),
            ("public-chapters", false, "1"),
        ] {
            let mut command = std::process::Command::new(std::env::current_exe().unwrap());
            command
                .args([
                    "seo_chapter_http::auth_read_seo_http_single_and_pack_share_live_map",
                    "--exact",
                    "--ignored",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env("TOR_CHAPTER_SEO_HTTP_TEST_CHILD", "1")
                .env("TOR_SEO_MODE", mode)
                .env("TOR_CHAPTER_SEO_HTTP_TEST_EXPECTED", ready)
                .env_remove("TOR_SEO_HTTP_READY")
                .env_remove("TOR_CHAPTER_SEO_HTTP_READY")
                .env_remove("TOR_CHAPTER_SEO_WORKER_ENABLED")
                .env("TOR_CHAPTER_SEO_RENDER_GENERATION", GENERATION.to_string())
                .env("TOR_PUBLIC_ORIGIN", TEST_ORIGIN)
                .env("TOR_FREE_S3_PUBLIC_ORIGIN", "http://127.0.0.1:9000");
            if legacy {
                command
                    .env("TOR_SEO_HTTP_READY", "1")
                    .env("TOR_CHAPTER_SEO_HTTP_READY", ready);
            }
            let status = command.status().unwrap();
            assert!(status.success(), "isolated HTTP gate {mode}/{ready}");
        }
        return;
    }
    let active = std::env::var("TOR_CHAPTER_SEO_HTTP_TEST_EXPECTED").as_deref() == Ok("1");
    for packed in [false, true] {
        let f = Fixture::new("Chapter SEO HTTP").await;
        f.enqueue("# Глава 1: SEO\nExact SEO HTTP marker.\n\nEND_OF_VERIFIED_CHAPTER")
            .await;
        assert_eq!(
            f.worker(packed).run_one().await.unwrap(),
            ChapterImportWorkerResult::Completed
        );
        pg(
            &f.url,
            &format!(
                "UPDATE books SET visibility='public',access_level='basic' WHERE id={};
                 DELETE FROM seo_chapter_delivery_evidence WHERE render_generation={GENERATION}",
                f.book
            ),
        );
        let id: i64 = pg(
            &f.url,
            &format!("SELECT min(id) FROM chapters WHERE book_id={}", f.book),
        )
        .parse()
        .unwrap();
        let pool = f.catalog.pool();
        let app = tor_web::router_with_postgres_reading_auth_free_s3(
            f.catalog.clone(),
            PgReader::new(pool.clone()),
            PgAccounts::from_pool(pool),
            (true, TEST_ORIGIN.to_owned()),
            None,
            f.author(),
        );
        let path = format!("/reader/{id}");
        let canonical = format!("{TEST_ORIGIN}{path}");
        let shard = format!("/sitemaps/chapters/{}", (id - 1) / 10_000);
        let (_, _, index) = send(&app, Method::GET, "/sitemap.xml", "guest").await;
        assert!(!index.contains("/sitemaps/chapters/"));
        let (status, _, _) = send(&app, Method::GET, &shard, "guest").await;
        assert_eq!(
            status,
            if active {
                StatusCode::OK
            } else {
                StatusCode::NOT_FOUND
            }
        );
        for agent in ["ordinary guest", "Googlebot"] {
            let (status, headers, body) = send(&app, Method::GET, &path, agent).await;
            assert_eq!(
                status,
                StatusCode::OK,
                "reader gate={active}, packed={packed}, agent={agent}"
            );
            assert_eq!(headers[header::CACHE_CONTROL], "no-store");
            if active {
                assert_eq!(headers["x-robots-tag"], "index,follow");
                assert!(body.contains("END_OF_VERIFIED_CHAPTER"));
                let head = body.split_once("</head>").unwrap().0;
                assert_eq!(head.matches("application/ld+json").count(), 1);
                assert!(head.contains("BreadcrumbList") && head.contains("isPartOf"));
                assert!(!head.contains("END_OF_VERIFIED_CHAPTER"));
                assert!(!body.contains("data-free-s3-chapter="));
                assert_eq!(body.matches("rel=\"canonical\"").count(), 1);
                assert!(body.contains(&format!("href=\"{canonical}\"")));
                assert!(!body.contains("not-the-canonical.example"));
            } else {
                assert_eq!(headers["x-robots-tag"], "noindex, nofollow");
                assert!(!body.contains("rel=\"canonical\""));
                assert!(!body.contains("application/ld+json"));
            }
        }
        if active {
            let (status, headers, body) = send(&app, Method::HEAD, &path, "guest").await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(headers["x-robots-tag"], "index,follow");
            assert!(body.is_empty());
            let (_, _, index) = send(&app, Method::GET, "/sitemap.xml", "guest").await;
            assert!(index.contains(&format!("{TEST_ORIGIN}{shard}</loc>")));
            let (status, headers, xml) = send(&app, Method::GET, &shard, "guest").await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(headers[header::CACHE_CONTROL], "no-store");
            assert!(xml.contains(&format!("<loc>{canonical}</loc>")));
            // Simulate deployment while the configured target already has
            // a real receipt but the pinned map has no eligible URLs. Neither
            // root discovery nor direct shard reads may leak the target.
            let pinned = GENERATION - 1;
            pg(
                &f.url,
                &format!(
                    "INSERT INTO seo_chapter_rollout(revision,active_generation)
                     VALUES(1,{pinned})"
                ),
            );
            let (code, _, index) = send(&app, Method::GET, "/sitemap.xml", "guest").await;
            assert_eq!(code, StatusCode::OK);
            assert!(!index.contains("/sitemaps/chapters/"));
            let (code, _, xml) = send(&app, Method::GET, &shard, "Googlebot").await;
            assert_eq!(code, StatusCode::OK);
            assert!(!xml.contains(&canonical));
            pg(
                &f.url,
                &format!("DELETE FROM seo_chapter_rollout WHERE active_generation={pinned}"),
            );
            let (_, _, restored) = send(&app, Method::GET, &shard, "guest").await;
            assert!(restored.contains(&canonical));
            let alias = format!("{path}?comment=ok");
            let (_, headers, body) = send(&app, Method::GET, &alias, "guest").await;
            assert_eq!(headers["x-robots-tag"], "noindex, nofollow");
            assert!(!body.contains("rel=\"canonical\""));
        }
        pg(
            &f.url,
            &format!(
                "UPDATE chapters SET admin_hold=TRUE WHERE id={id};
                 UPDATE outbox_events SET dead_at=clock_timestamp()
                 WHERE event_type='GuestPrefixPrepare' AND aggregate_id={id}
                   AND delivered_at IS NULL AND dead_at IS NULL"
            ),
        );
        let (status, headers, body) = send(&app, Method::GET, &path, "guest").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(headers["x-robots-tag"], "noindex, nofollow");
        assert!(!body.contains("END_OF_VERIFIED_CHAPTER"));
        let (_, _, index) = send(&app, Method::GET, "/sitemap.xml", "guest").await;
        assert!(!index.contains("/sitemaps/chapters/"));
        if active {
            let (_, _, xml) = send(&app, Method::GET, &shard, "guest").await;
            assert!(!xml.contains(&canonical));
        }
        pg(
            &f.url,
            &format!(
                "DELETE FROM seo_chapter_delivery_evidence WHERE render_generation={GENERATION}"
            ),
        );
    }
}
