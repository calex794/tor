//! FUZZ-02C1: bounded authorization and checkout mutation campaign.
//! Synthetic actors, wallet and paid chapters on disposable tor_ci only.
use super::{
    account, book, chapter, finance, json_body, pg, post, Body, PgAccounts, PgCatalog, PgReader,
    Request, Router, StatusCode, Value, ORIGIN,
};
use axum::{body::to_bytes, http::header, response::Response};
use serde_json::json;
use std::time::Duration;
use tor_accounts::services::security::{generate_session_token, session_token_digest};
use tower::ServiceExt;

const SINGLE: &str = "/api/v1/purchases";
const BATCH: &str = "/api/v1/purchases/batch";
const LIBRARY: &str = "/api/v1/me/library";
const SEEDS: [u64; 2] = [0x544f_522d_4155_5448, 0x9e37_79b9_7f4a_7c15];
const FAMILY_COUNT: usize = 8;
const ROUNDS: usize = 8;

struct Generator(u64);

impl Generator {
    fn index(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % u64::try_from(bound).unwrap()).unwrap()
    }
}

struct InvalidRequest {
    cookie: String,
    origin: String,
    csrf: String,
    key: String,
    body: Value,
    expected: StatusCode,
    extractor_rejection: bool,
}

impl InvalidRequest {
    fn new(token: &str, csrf: &str, body: &Value) -> Self {
        Self {
            cookie: format!("tor-dev-session={token}; tor-dev-csrf={csrf}"),
            origin: ORIGIN.to_owned(),
            csrf: csrf.to_owned(),
            key: format!("{}8", "A".repeat(42)),
            body: body.clone(),
            expected: StatusCode::UNPROCESSABLE_ENTITY,
            extractor_rejection: false,
        }
    }

    fn offer(&mut self, batch: bool) -> &mut Value {
        if batch {
            &mut self.body["chapters"][0]
        } else {
            &mut self.body
        }
    }

    fn mutate(
        &mut self,
        family: usize,
        generator: &mut Generator,
        token: &str,
        unknown: &str,
        batch: bool,
    ) {
        match family {
            0 => {
                self.expected = StatusCode::UNAUTHORIZED;
                let cookies = [
                    String::new(),
                    "tor-dev-session=".to_owned(),
                    "tor-dev-session=short".to_owned(),
                    format!("tor-dev-session={unknown}"),
                    format!("tor-dev-session={token}; tor-dev-session={token}"),
                    format!("tor-dev-session={token}; tor-dev-session={unknown}"),
                ];
                self.cookie = cookies[generator.index(cookies.len())].clone();
            }
            1 => {
                self.expected = StatusCode::FORBIDDEN;
                let origins = [
                    "null",
                    "http://127.0.0.1:1",
                    "https://127.0.0.1:3098",
                    "http://127.0.0.1:3098/",
                ];
                self.origin = origins[generator.index(origins.len())].to_owned();
            }
            2 => {
                self.expected = StatusCode::FORBIDDEN;
                let csrf = ["", "invalid", "0", "not-the-fixture-token"];
                self.csrf = csrf[generator.index(csrf.len())].to_owned();
            }
            3 => {
                let keys = [
                    String::new(),
                    "short".to_owned(),
                    "A".repeat(42),
                    "A".repeat(44),
                    "B".repeat(43),
                    "!".repeat(43),
                ];
                self.key = keys[generator.index(keys.len())].clone();
            }
            4 | 5 => {
                let ids = [
                    "",
                    "0",
                    "-1",
                    "+1",
                    "9223372036854775808",
                    "18446744073709551616",
                    "invalid",
                ];
                let field = if family == 4 {
                    "chapter_id"
                } else {
                    "expected_version_id"
                };
                self.offer(batch)[field] = json!(ids[generator.index(ids.len())]);
            }
            6 => {
                let amounts = [0, -1, -100, i64::MIN];
                self.offer(batch)["expected_price_minor"] =
                    json!(amounts[generator.index(amounts.len())]);
            }
            7 => {
                let fields = ["user_id", "wallet_id", "actor_id", "unexpected"];
                let field = fields[generator.index(fields.len())];
                self.body[field] = json!("synthetic");
                self.extractor_rejection = true;
            }
            _ => unreachable!("fixed mutation family"),
        }
    }

    fn request(&self, route: &str) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri(route)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, self.cookie.as_str())
            .header(header::ORIGIN, self.origin.as_str())
            .header("x-csrf-token", self.csrf.as_str())
            .header("idempotency-key", self.key.as_str())
            .body(Body::from(self.body.to_string()))
            .unwrap()
    }
}

async fn send(app: &Router, request: Request<Body>) -> Response {
    tokio::time::timeout(Duration::from_secs(5), app.clone().oneshot(request))
        .await
        .expect("fixture HTTP timeout")
        .expect("fixture HTTP response")
}

async fn assert_denied(
    response: Response,
    status: StatusCode,
    extractor_rejection: bool,
    label: &str,
) {
    assert_eq!(response.status(), status, "{label}");
    assert!(
        !response.headers().contains_key(header::SET_COOKIE),
        "{label}"
    );
    assert!(
        !response.headers().contains_key(header::LOCATION),
        "{label}"
    );
    if !extractor_rejection {
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "no-store",
            "{label}"
        );
    }
    let bytes = to_bytes(response.into_body(), 32 * 1024).await.unwrap();
    let body = String::from_utf8_lossy(&bytes);
    for marker in ["S020 PRIVATE BODY", "\"purchase_id\"", "\"balance_minor\""] {
        assert!(!body.contains(marker), "{label}: private receipt or body");
    }
}

async fn library(app: &Router, token: &str) -> Response {
    let request = Request::builder()
        .uri(LIBRARY)
        .header(header::COOKIE, format!("tor-dev-session={token}"))
        .body(Body::empty())
        .unwrap();
    send(app, request).await
}

fn offer(edition: (i64, i64)) -> Value {
    json!({
        "chapter_id": edition.0.to_string(),
        "expected_version_id": edition.1.to_string(),
        "expected_price_minor": 100
    })
}

struct Fixture {
    buyer: i64,
    token: String,
    csrf: String,
    one: Value,
    batch: Value,
}

impl Fixture {
    async fn create(url: &str, accounts: &PgAccounts) -> Self {
        let (owner, _) = account(accounts, "fuzz-owner").await;
        let (buyer, token) = account(accounts, "fuzz-buyer").await;
        pg(
            url,
            &format!(
                "INSERT INTO reader_wallet_accounts(user_id,balance_minor,currency)
                 VALUES({buyer},1000,'RUB')"
            ),
        );
        let book_id = book(url, owner, &format!("ci:fuzz:checkout:{buyer}"), "basic");
        Self {
            buyer,
            token,
            csrf: generate_session_token(),
            one: offer(chapter(url, book_id, 1)),
            batch: json!({"chapters": [
                offer(chapter(url, book_id, 2)),
                offer(chapter(url, book_id, 3))
            ]}),
        }
    }

    async fn mutations(&self, app: &Router, url: &str) {
        let unknown = generate_session_token();
        let mut count = 0;
        for seed in SEEDS {
            let mut generator = Generator(seed);
            for (route, body, batch) in [(SINGLE, &self.one, false), (BATCH, &self.batch, true)] {
                for family in 0..FAMILY_COUNT {
                    for round in 0..ROUNDS {
                        let label = format!(
                            "seed={seed:#018x} route={route} family={family} round={round}"
                        );
                        let mut invalid = InvalidRequest::new(&self.token, &self.csrf, body);
                        invalid.mutate(family, &mut generator, &self.token, &unknown, batch);
                        let response = send(app, invalid.request(route)).await;
                        assert_denied(
                            response,
                            invalid.expected,
                            invalid.extractor_rejection,
                            &label,
                        )
                        .await;
                        count += 1;
                    }
                    assert_eq!(finance(url, self.buyer), (1000, 0, 0, 0));
                }
            }
        }
        assert_eq!(count, 256);
        println!("FUZZ-02C1: {count} rejected checkout requests; finance unchanged");
    }

    async fn purchase_controls(&self, app: &Router, url: &str) {
        for (route, body, key, expected) in [
            (SINGLE, &self.one, 'D', (900, 1, 1, 1)),
            (BATCH, &self.batch, 'E', (700, 3, 3, 3)),
        ] {
            for replay in [false, true] {
                let response = post(app, &self.token, &self.csrf, key, route, body.clone()).await;
                assert_eq!(response.status(), StatusCode::OK);
                assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
                assert_eq!(json_body(response).await["replayed"], replay);
                assert_eq!(finance(url, self.buyer), expected);
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires exact disposable tor_ci and enabled synthetic checkout"]
async fn s020_age_checkout_http_fuzz_authorization_and_finance() {
    assert_eq!(
        std::env::var("TOR_PAID_CHECKOUT_ENABLED").as_deref(),
        Ok("1")
    );
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated database");
    assert!(
        url == "postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci",
        "refuse any non-fixture database URL"
    );
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool().clone();
    let accounts = PgAccounts::from_pool(pool.clone());
    let fixture = Fixture::create(&url, &accounts).await;
    let app = tor_web::router_with_postgres_reading_auth(
        catalog,
        PgReader::new(pool.clone()),
        accounts.clone(),
        false,
        ORIGIN.to_owned(),
    );
    let initial = library(&app, &fixture.token).await;
    assert_eq!(initial.status(), StatusCode::OK);
    assert_eq!(initial.headers()[header::CACHE_CONTROL], "no-store");
    assert!(json_body(initial).await["items"]
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(finance(&url, fixture.buyer), (1000, 0, 0, 0));

    fixture.mutations(&app, &url).await;
    fixture.purchase_controls(&app, &url).await;

    accounts
        .revoke_session(&session_token_digest(&fixture.token))
        .await
        .unwrap();
    assert_denied(
        library(&app, &fixture.token).await,
        StatusCode::UNAUTHORIZED,
        false,
        "revoked library",
    )
    .await;
    for (route, body, key) in [(SINGLE, &fixture.one, 'D'), (BATCH, &fixture.batch, 'E')] {
        let response = post(
            &app,
            &fixture.token,
            &fixture.csrf,
            key,
            route,
            body.clone(),
        )
        .await;
        assert_denied(
            response,
            StatusCode::UNAUTHORIZED,
            false,
            "revoked purchase",
        )
        .await;
    }
    assert_eq!(finance(&url, fixture.buyer), (700, 3, 3, 3));
    println!("FUZZ-02C1: 256 mutations + 8 controls; replay and revocation invariant");
    pool.close().await;
}
