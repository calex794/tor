//! FUZZ-02C2: exercise protected text/image grants in the real MinIO fixture.
//! All generated mutations must fail before spending the buyer's signing quota.
use super::super::{
    asset_fixture, decode, env, generate_session_token, json, paid_page, pg, session_token_digest,
    to_bytes, user, Body, Duration, PgAccounts, Request, Response, Router, StatusCode, Value,
    ENDPOINT, MARKDOWN, ORIGIN,
};
use axum::http::header;
use tower::ServiceExt;

const SEEDS: [u64; 2] = [0x544f_522d_5041_4944, 0x9e37_79b9_7f4a_7c15];

struct Generator(u64);

impl Generator {
    fn choose<'a>(&mut self, values: &[&'a str]) -> &'a str {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        let index = usize::try_from(self.0 % u64::try_from(values.len()).unwrap()).unwrap();
        values[index]
    }
}

fn route(chapter: &str, asset: Option<&str>) -> String {
    match asset {
        Some(object) => {
            format!("/api/v1/reader/chapters/{chapter}/assets/{object}/delivery-grants")
        }
        None => format!("/api/v1/reader/chapters/{chapter}/delivery-grants"),
    }
}

struct GrantRequest {
    path: String,
    cookie: String,
    origin: String,
    csrf: String,
    body: Value,
}

impl GrantRequest {
    fn new(
        chapter: &str,
        asset: Option<&str>,
        session: &str,
        csrf: &str,
        purchase: i64,
    ) -> Self {
        Self {
            path: route(chapter, asset),
            cookie: format!("tor-dev-session={session}; tor-dev-csrf={csrf}"),
            origin: ORIGIN.to_owned(),
            csrf: csrf.to_owned(),
            body: json!({"purchase_id": purchase.to_string()}),
        }
    }

    fn mutate(
        &mut self,
        family: usize,
        rng: &mut Generator,
        (chapter, asset): (&str, Option<&str>),
        (session, unknown): (&str, &str),
    ) -> StatusCode {
        match family {
            0 => {
                let cookies = [
                    "",
                    "tor-dev-session=",
                    "tor-dev-session=short",
                    "tor-dev-session=invalid",
                ];
                self.cookie = match rng.choose(&["missing", "unknown", "duplicate"]) {
                    "unknown" => format!("tor-dev-session={unknown}"),
                    "duplicate" => {
                        format!("tor-dev-session={session}; tor-dev-session={unknown}")
                    }
                    _ => rng.choose(&cookies).to_owned(),
                };
                StatusCode::UNAUTHORIZED
            }
            1 => {
                self.origin = rng
                    .choose(&[
                        "null",
                        "http://127.0.0.1:1",
                        "https://127.0.0.1:3098",
                        "http://127.0.0.1:3098/",
                    ])
                    .to_owned();
                StatusCode::FORBIDDEN
            }
            2 => {
                self.csrf = rng.choose(&["", "0", "invalid", "short"]).to_owned();
                StatusCode::FORBIDDEN
            }
            3 => {
                let invalid = rng.choose(&["0", "-1", "9223372036854775808", "invalid"]);
                self.path = match asset {
                    Some(_) => route(chapter, Some(invalid)),
                    None => route(invalid, None),
                };
                StatusCode::NOT_FOUND
            }
            4 => {
                self.body["purchase_id"] = json!(rng.choose(&[
                    "",
                    "0",
                    "-1",
                    "9223372036854775808",
                    "invalid"
                ]));
                StatusCode::UNPROCESSABLE_ENTITY
            }
            5 => {
                let field = rng.choose(&["actor_id", "version_id", "object_key", "unexpected"]);
                self.body[field] = json!("synthetic");
                StatusCode::UNPROCESSABLE_ENTITY
            }
            _ => unreachable!("fixed family"),
        }
    }

    async fn send(self, app: &Router) -> Response {
        let request = Request::builder()
            .method("POST")
            .uri(self.path)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, self.cookie)
            .header(header::ORIGIN, self.origin)
            .header("x-csrf-token", self.csrf)
            .body(Body::from(self.body.to_string()))
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), app.clone().oneshot(request))
            .await
            .expect("fixture grant timeout")
            .expect("fixture grant response")
    }
}

async fn denied(response: Response, expected: StatusCode, extractor: bool, label: &str) {
    assert_eq!(response.status(), expected, "{label}");
    assert!(!response.headers().contains_key(header::SET_COOKIE));
    assert!(!response.headers().contains_key(header::LOCATION));
    let cache = response.headers().get(header::CACHE_CONTROL).cloned();
    let bytes = to_bytes(response.into_body(), 8192).await.unwrap();
    if !extractor {
        assert_eq!(cache.unwrap(), "no-store", "{label}");
        assert!(bytes.is_empty(), "{label}: handler denial must be empty");
    }
    let body = String::from_utf8_lossy(&bytes);
    for marker in [
        MARKDOWN,
        "ciphertext_url",
        "wrapped_key",
        "X-Amz-",
        "data-paid-chapter-reader",
    ] {
        assert!(!body.contains(marker), "{label}: protected data in denial");
    }
}

fn snapshot(url: &str, buyer: i64, other: i64) -> String {
    pg(
        url,
        &format!(
            "SELECT concat_ws('|',
                (SELECT balance_minor FROM reader_wallet_accounts WHERE user_id={buyer}),
                (SELECT count(*) FROM chapter_purchase_facts WHERE user_id IN ({buyer},{other})),
                (SELECT count(*) FROM reader_wallet_entries WHERE user_id IN ({buyer},{other})),
                (SELECT count(*) FROM library_purchased_chapters WHERE user_id IN ({buyer},{other})),
                (SELECT count(*) FROM chapter_purchase_first_exposures WHERE user_id IN ({buyer},{other})))"
        ),
    )
}

async fn mutations(
    app: &Router,
    chapter: &str,
    purchase: i64,
    (session, csrf): (&str, &str),
) {
    let unknown = generate_session_token();
    let mut count = 0;
    for seed in SEEDS {
        let mut rng = Generator(seed);
        for asset in [None, Some(asset_fixture::ASSET_OBJECT_ID)] {
            for family in 0..6 {
                for round in 0..8 {
                    let label = format!(
                        "seed={seed:#018x} asset={} family={family} round={round}",
                        asset.is_some()
                    );
                    let mut request = GrantRequest::new(chapter, asset, session, csrf, purchase);
                    let status = request.mutate(
                        family,
                        &mut rng,
                        (chapter, asset),
                        (session, &unknown),
                    );
                    denied(request.send(app).await, status, family == 5, &label).await;
                    count += 1;
                }
            }
        }
    }
    assert_eq!(count, 192);
    println!("FUZZ-02C2: 192 malformed grant requests denied");
}

async fn ownership_controls(
    app: &Router,
    accounts: &PgAccounts,
    (chapter, purchase, _version): (i64, i64, i64),
    (other_session, csrf): (&str, &str),
) {
    let chapter_text = chapter.to_string();
    for status in [StatusCode::FORBIDDEN, StatusCode::UNAUTHORIZED] {
        let page = paid_page(app, chapter, purchase, other_session).await;
        denied(page, status, false, "foreign or revoked reader").await;
        for asset in [None, Some(asset_fixture::ASSET_OBJECT_ID)] {
            let request = GrantRequest::new(&chapter_text, asset, other_session, csrf, purchase);
            denied(
                request.send(app).await,
                status,
                false,
                "foreign or revoked grant",
            )
            .await;
        }
        if status == StatusCode::FORBIDDEN {
            accounts
                .revoke_session(&session_token_digest(other_session))
                .await
                .unwrap();
        }
    }
}

async fn positive_controls(
    app: &Router,
    (chapter, purchase, version): (i64, i64, i64),
    (session, csrf): (&str, &str),
) {
    let page = paid_page(app, chapter, purchase, session).await;
    assert_eq!(page.status(), StatusCode::OK);
    let html = to_bytes(page.into_body(), 128 * 1024).await.unwrap();
    let html = String::from_utf8_lossy(&html);
    assert!(html.contains("data-paid-chapter-reader"));
    assert!(!html.contains(MARKDOWN));
    assert!(!html.contains("X-Amz-"));

    let request = GrantRequest::new(
        &chapter.to_string(),
        Some(asset_fixture::ASSET_OBJECT_ID),
        session,
        csrf,
        purchase,
    );
    let response = request.send(app).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    let grant = decode(response).await;
    assert_eq!(grant["schema"], "tor.paid_asset_delivery.v1");
    assert_eq!(grant["version_id"], version.to_string());
    assert_eq!(grant["object_id"], asset_fixture::ASSET_OBJECT_ID);
    assert!(grant["content"]["ciphertext_url"]
        .as_str()
        .is_some_and(|url| url.starts_with(ENDPOINT)));
    assert!(!grant.to_string().contains(MARKDOWN));
}

pub(super) async fn verify(
    app: &Router,
    url: &str,
    accounts: &PgAccounts,
    (buyer, session, csrf): (i64, &str, &str),
    edition: (i64, i64, i64),
) {
    assert_eq!(url, "postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci");
    assert_eq!(env::var("TOR_TEST_S3_ENDPOINT").as_deref(), Ok(ENDPOINT));
    let (other, other_session) = user(accounts, "fuzz-paid-outsider@tor-ci.example").await;
    let before = snapshot(url, buyer, other);
    assert!(before.starts_with("250|2|2|2|"), "fixture purchases and wallet");
    mutations(app, &edition.0.to_string(), edition.1, (session, csrf)).await;
    assert_eq!(snapshot(url, buyer, other), before);
    ownership_controls(app, accounts, edition, (&other_session, csrf)).await;
    assert_eq!(snapshot(url, buyer, other), before);
    positive_controls(app, edition, (session, csrf)).await;
    assert_eq!(snapshot(url, buyer, other), before);
    println!("FUZZ-02C2: 192 generated + 8 controls; purchase/exposure invariants intact");
}
