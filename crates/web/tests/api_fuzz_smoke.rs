//! FUZZ-02A: bounded, seeded HTTP mutation smoke over the real demo Axum router.
//! No external HTTP client, database, object store, credentials or new dependencies.
//! A failure reports the synthetic request and seed/case for exact replay.
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tor_books::repositories::InMemoryCatalog;
use tower::ServiceExt;

const SEEDS: [u64; 2] = [0x544f_522d_4655_5a5a, 0x9e37_79b9_7f4a_7c15];
const ROUNDS: usize = 128;

struct Generator(u64);

impl Generator {
    fn index(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % u64::try_from(bound).unwrap()).unwrap()
    }

    fn token(&mut self) -> String {
        const EDGES: [&str; 16] = [
            "0",
            "1",
            "100",
            "101",
            "-1",
            "18446744073709551615",
            "18446744073709551616",
            "%00",
            "%FF",
            "%D0%BA",
            "%2F",
            "%26",
            "%3D",
            "%20",
            "%25",
            "a",
        ];
        if self.index(3) == 0 {
            return EDGES[self.index(EDGES.len())].to_owned();
        }
        let count = self.index(16) + 1;
        let mut value = String::new();
        for _ in 0..count {
            value.push_str(EDGES[self.index(EDGES.len())]);
        }
        value
    }
}

async fn get(app: &Router, path: &str, label: &str) -> (StatusCode, Vec<u8>) {
    let request = Request::builder()
        .uri(path)
        .body(Body::empty())
        .unwrap_or_else(|error| panic!("{label}: invalid generated URI {path}: {error}"));
    tokio::time::timeout(Duration::from_secs(3), async {
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        assert!(!status.is_server_error(), "{label}: {path}: {status}");
        assert!(
            !response.headers().contains_key("location"),
            "{label}: unexpected redirect: {path}"
        );
        let body = to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap_or_else(|error| panic!("{label}: response size/read {path}: {error}"));
        (status, body.to_vec())
    })
    .await
    .unwrap_or_else(|_| panic!("{label}: request timed out: {path}"))
}

async fn catalog(app: &Router, path: &str, exact: Option<usize>, label: &str) {
    let (status, bytes) = get(app, path, label).await;
    assert!(
        status == StatusCode::OK || status == StatusCode::BAD_REQUEST,
        "{label}: catalog {path}: {status}"
    );
    if exact.is_some() {
        assert_eq!(status, StatusCode::OK, "{label}: {path}");
    }
    if status == StatusCode::OK {
        let rows: Vec<Value> = serde_json::from_slice(&bytes)
            .unwrap_or_else(|error| panic!("{label}: invalid catalog JSON {path}: {error}"));
        assert!(!rows.is_empty() && rows.len() <= 2, "{label}: {path}");
        if let Some(limit) = exact {
            assert_eq!(rows.len(), limit.min(2), "{label}: {path}");
        }
        for (index, row) in rows.iter().enumerate() {
            assert_eq!(
                row["id"].as_u64(),
                Some(u64::try_from(index + 1).unwrap()),
                "{label}: unexpected or private book: {path}"
            );
        }
    }
    assert!(
        !String::from_utf8_lossy(&bytes).contains("Закрытый черновик"),
        "{label}: draft leaked: {path}"
    );
}

async fn denied(app: &Router, path: &str, label: &str) {
    let (status, bytes) = get(app, path, label).await;
    assert!(
        status == StatusCode::BAD_REQUEST || status == StatusCode::NOT_FOUND,
        "{label}: demo-only denial {path}: {status}"
    );
    let body = String::from_utf8_lossy(&bytes);
    for marker in ["Закрытый черновик", "X-Amz-", "staging/covers/"] {
        assert!(
            !body.contains(marker),
            "{label}: unexpected disclosure: {path}"
        );
    }
}

#[tokio::test]
async fn api_fuzz_smoke() {
    let app = tor_web::router(Arc::new(InMemoryCatalog::demo()));

    // Positive and negative controls ensure this is not an all-404 test.
    for limit in 1..=100 {
        let path = format!("/api/v1/books?limit={limit}");
        catalog(&app, &path, Some(limit), "positive control").await;
    }
    for value in ["0", "101", "-1", "", "a", "%00", "18446744073709551616"] {
        let path = format!("/api/v1/books?limit={value}");
        let (status, _) = get(&app, &path, "negative control").await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}");
    }
    for path in [
        "/api/v1/books/1/toc",
        "/api/v1/books/1/toc/window?around_chapter_id=1",
        "/api/v1/chapters/1/read",
        "/api/v1/covers/1/card.webp/direct-grant",
    ] {
        let (status, _) = get(&app, path, "unavailable control").await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }

    for seed in SEEDS {
        let mut generator = Generator(seed);
        for case in 0..ROUNDS {
            let label = format!("seed={seed:#018x} case={case}");
            let id = generator.token();
            let input = generator.token();
            let limit = generator.token();
            let query = match generator.index(4) {
                0 => format!("limit={limit}"),
                1 => format!("limit={limit}&limit={input}"),
                2 => format!("limit={limit}&unused={input}"),
                _ => format!("unused={input}"),
            };
            let path = format!("/api/v1/books?{query}");
            catalog(&app, &path, None, &label).await;
            let position = match generator.index(4) {
                0 => format!("around_chapter_id={input}"),
                1 => format!("before={input}"),
                2 => format!("after={input}"),
                _ => format!("before={input}&after={input}"),
            };
            for path in [
                format!("/api/v1/books/{id}/toc?limit={limit}&after={input}"),
                format!("/api/v1/books/{id}/toc/window?{position}&limit={limit}"),
                format!("/api/v1/chapters/{id}/read"),
                format!("/api/v1/covers/{id}/{input}/direct-grant"),
            ] {
                denied(&app, &path, &label).await;
            }
        }
    }
    println!("FUZZ-02A: 1280 generated requests + 111 controls, 2 fixed seeds");
}
