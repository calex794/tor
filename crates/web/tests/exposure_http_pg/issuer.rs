//! Exercise the real reader, issuer, and collector as the application role.
use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};

async fn control(app: &Router, cookies: &str, csrf: &str, body: &Value) -> Response {
    app.clone()
        .oneshot(
            Request::post(API)
                .header(header::ORIGIN, ORIGIN)
                .header(header::COOKIE, cookies)
                .header(header::CONTENT_TYPE, "application/vnd.tor.reading+json")
                .header("x-tor-observation", "1")
                .header("x-csrf-token", csrf)
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap()
}

async fn reply(response: Response) -> Value {
    private(&response, StatusCode::OK);
    serde_json::from_str(&text(response).await).unwrap()
}

fn tag(value: &Value) -> [u8; 32] {
    URL_SAFE_NO_PAD
        .decode(value["grant"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap()
}

async fn page(app: &Router, chapter: i64, cookies: &str) -> String {
    let path = format!("/reader/{chapter}");
    let page = super::super::send(app, "GET", &path, cookies, ORIGIN, "").await;
    assert_eq!(page.status(), StatusCode::OK);
    assert_eq!(page.headers()[header::CACHE_CONTROL], "no-store");
    text(page).await
}

fn seed(f: &Fixture) -> (i64, i64) {
    let chapter = sql(
        &f.url,
        &format!(
            "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
             VALUES({},1,'Reading test','public','free',0) RETURNING id",
            f.book
        ),
    )
    .parse()
    .unwrap();
    let version = sql(
        &f.url,
        &format!(
            "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
             VALUES({chapter},1,'Full reading test') RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    sql(
        &f.url,
        &format!(
            "INSERT INTO chapter_publications(chapter_id,version_id) VALUES({chapter},{version})"
        ),
    );
    (chapter, version)
}

// Move the already issued test grant to the renewal boundary without
// sleeping thirteen minutes or adding a production clock override.
fn near_expiry(f: &Fixture, sid: i64, edition: i64, issued: u64) -> Value {
    let owner = std::env::var("MIGRATOR_URL").unwrap();
    assert!(owner.starts_with("postgresql://tor_migrator:"));
    assert!(owner.ends_with(&format!(
        "@127.0.0.1:{}/tor_ci",
        std::env::var("FLOW_TEST_PG_PORT").unwrap_or_else(|_| "5432".into())
    )));
    let started = issued - 800;
    let scope = Scope {
        session_id: u64::try_from(sid).unwrap(),
        edition_id: u64::try_from(edition).unwrap(),
        epoch: sql(
            &f.url,
            &format!("SELECT epoch FROM flow_reading_sessions WHERE sid={sid}"),
        )
        .parse()
        .unwrap(),
        binding: session_token_digest(f.cookie.strip_prefix("tor-dev-session=").unwrap()),
        session_started_at: started,
    };
    let (tag, grant) = Keyring::new(Key::new(1, [5; 32]).unwrap(), None)
        .unwrap()
        .reading_grants()
        .unwrap()
        .issue(scope, started)
        .unwrap();
    let digest = hex::encode(Sha256::digest(tag));
    let end = grant.expires_at();
    sql(
        &owner,
        &format!(
            "BEGIN; UPDATE flow_reading_sessions SET started_at={started} WHERE sid={sid};
             UPDATE flow_reading_grants SET digest=decode('{digest}','hex'),
             issued_at={started},expires_at={end} WHERE sid={sid}; COMMIT"
        ),
    );
    json!({"action":"renew","grant":URL_SAFE_NO_PAD.encode(tag)})
}

// Synchronize with a separate real writer. Keep the parent locked past
// the first 50ms budget, then release it while the same HTTP call retries.
async fn contend(app: &Router, f: &Fixture, cookies: &str, packet: SignedFrame, sid: i64) {
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;
    let mut child = Command::new("psql")
        .args(["-XAtq", "-v", "ON_ERROR_STOP=1", "--dbname", &f.url])
        .env(
            "PGOPTIONS",
            "-c statement_timeout=5000 -c idle_in_transaction_session_timeout=10000",
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    writeln!(
        input,
        "BEGIN; SELECT sid FROM flow_reading_sessions WHERE sid={sid} FOR UPDATE;"
    )
    .unwrap();
    input.flush().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    assert_eq!(line.trim(), sid.to_string());
    private(
        &send(app, cookies, packet).await,
        StatusCode::SERVICE_UNAVAILABLE,
    );
    let release = async {
        tokio::time::sleep(Duration::from_millis(85)).await;
        writeln!(input, "ROLLBACK;").unwrap();
        drop(input);
        assert!(child.wait().unwrap().success());
    };
    let (result, ()) = tokio::join!(send(app, cookies, packet), release);
    private(&result, StatusCode::NO_CONTENT);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn verified_render_automatic_start_renewal_and_erasure() {
    let f = Fixture::new().await;
    let (chapter, version) = seed(&f);
    let catalog = PgCatalog::connect(&f.url).await.unwrap();
    let router = tor_web::router_with_postgres_reading_auth(
        catalog.clone(),
        PgReader::new(catalog.pool()),
        PgAccounts::from_pool(catalog.pool()),
        false,
        ORIGIN.into(),
    );
    let keys = Keyring::new(Key::new(1, [5; 32]).unwrap(), None).unwrap();
    let app = f.runtime.clone().with_compact_engine(keys).attach(router);
    let csrf = generate_session_token();
    let cookies = format!("{}; tor-dev-csrf={csrf}", f.cookie);
    let marker = "<meta name=\"tor-reading-offer\" content=\"";
    let guest_html = page(&app, chapter, "").await;
    assert!(guest_html.contains(marker));
    let guest_offer = guest_html
        .split_once(marker)
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let guest_token = guest_html
        .split_once("data-flow-guest=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let guest_start = json!({"action":"start","offer":guest_offer});
    let guest_request = |token: &str, cookie: &str| {
        Request::post(API)
            .header(header::ORIGIN, ORIGIN)
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, "application/vnd.tor.reading+json")
            .header("x-tor-observation", "1")
            .header("x-tor-reading-guest", token)
            .body(Body::from(guest_start.to_string()))
            .unwrap()
    };
    private(
        &app.clone()
            .oneshot(guest_request(&generate_session_token(), ""))
            .await
            .unwrap(),
        StatusCode::FORBIDDEN,
    );
    private(
        &app.clone()
            .oneshot(guest_request(guest_token, &cookies))
            .await
            .unwrap(),
        StatusCode::FORBIDDEN,
    );
    let anonymous = reply(
        app.clone()
            .oneshot(guest_request(guest_token, ""))
            .await
            .unwrap(),
    )
    .await;
    let guest_sid = i64::from_be_bytes(
        URL_SAFE_NO_PAD.decode(guest_offer).unwrap()[..8]
            .try_into()
            .unwrap(),
    );
    assert_eq!(
        sql(&f.url, &format!("SELECT count(*) FROM flow_reading_grants g JOIN flow_reading_sessions s USING(sid) WHERE sid={guest_sid} AND s.guest AND g.source=5")),
        "1"
    );
    let guest_frame = SignedFrame {
        tag: tag(&anonymous),
        frame: ReadingFrame::new(anonymous["issued_at"].as_u64().unwrap() / 900 * 30, 0, 0, 1)
            .unwrap(),
    };
    let bytes = guest_frame.encode();
    private(
        &app.clone()
            .oneshot(
                Request::post(API)
                    .header(header::ORIGIN, ORIGIN)
                    .header(header::CONTENT_TYPE, "application/octet-stream")
                    .header("x-tor-observation", "1")
                    .header("x-tor-reading-guest", guest_token)
                    .body(Body::from(bytes.to_vec()))
                    .unwrap(),
            )
            .await
            .unwrap(),
        StatusCode::NO_CONTENT,
    );
    assert_eq!(
        sql(&f.url, &format!("SELECT count(*) FROM flow_reading_editions WHERE sid={guest_sid} AND edition={version} AND segments=1")),
        "1"
    );
    let html = page(&app, chapter, &cookies).await;
    let offer = html
        .split_once(marker)
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let raw = URL_SAFE_NO_PAD.decode(offer).unwrap();
    let sid = i64::from_be_bytes(raw[..8].try_into().unwrap());
    let count = format!("SELECT count(*) FROM flow_reading_grants WHERE sid={sid}");
    let start = json!({"action":"start","offer":offer});
    let refused = json!({"action":"start","offer":offer,"chapter":chapter});
    private(
        &control(&app, &cookies, &csrf, &refused).await,
        StatusCode::BAD_REQUEST,
    );
    private(
        &control(&app, &cookies, "invalid", &start).await,
        StatusCode::FORBIDDEN,
    );
    let mut forged = start.clone();
    forged["edition"] = json!(version);
    private(
        &control(&app, &cookies, &csrf, &forged).await,
        StatusCode::BAD_REQUEST,
    );
    assert_eq!(sql(&f.url, &count), "0");
    let (one, two) = tokio::join!(
        control(&app, &cookies, &csrf, &start),
        control(&app, &cookies, &csrf, &start)
    );
    let first = reply(one).await;
    assert_eq!(tag(&first), tag(&reply(two).await));
    let issued = first["issued_at"].as_u64().unwrap();
    assert_eq!(first["expires_at"], issued + 900);
    let early = json!({"action":"renew","grant":first["grant"]});
    assert_eq!(
        tag(&first),
        tag(&reply(control(&app, &cookies, &csrf, &early).await).await)
    );
    assert_eq!(sql(&f.url, &count), "1");

    let tab = page(&app, chapter, &cookies).await;
    let other = tab.split_once(marker).unwrap().1.split('"').next().unwrap();
    assert_ne!(other, offer);
    let another = json!({"action":"start","offer":other});
    let shared = reply(control(&app, &cookies, &csrf, &another).await).await;
    assert_eq!(tag(&shared), tag(&first));
    assert_eq!(sql(&f.url, &count), "1");

    let renew = near_expiry(&f, sid, version, issued);
    let second = reply(control(&app, &cookies, &csrf, &renew).await).await;
    assert_ne!(renew["grant"], second["grant"]);
    assert_eq!(
        tag(&second),
        tag(&reply(control(&app, &cookies, &csrf, &renew).await).await)
    );
    assert_eq!(sql(&f.url, &count), "2");
    let window = second["issued_at"].as_u64().unwrap() / 900 * 30;
    let packet = SignedFrame {
        tag: tag(&second),
        frame: ReadingFrame::new(window, 0, 0, 1).unwrap(),
    };
    contend(&app, &f, &cookies, packet, sid).await;
    let state =
        format!("SELECT count(*) FROM flow_reading_editions WHERE sid={sid} AND edition={version}");
    assert_eq!(sql(&f.url, &state), "1");
    sql(
        &f.url,
        &format!(
            "WITH next AS (INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
               VALUES({chapter},2,'Replaced') RETURNING id)
             UPDATE chapter_publications SET version_id=next.id FROM next WHERE chapter_id={chapter}"
        ),
    );
    private(
        &control(&app, &cookies, &csrf, &renew).await,
        StatusCode::FORBIDDEN,
    );
    // A committed retry remains idempotent, but a new mask must not be
    // admitted after the edition is replaced, even under the same grant.
    private(&send(&app, &cookies, packet).await, StatusCode::NO_CONTENT);
    let changed = SignedFrame {
        tag: tag(&second),
        frame: ReadingFrame::new(window, 0, 0, 3).unwrap(),
    };
    private(&send(&app, &cookies, changed).await, StatusCode::FORBIDDEN);
    let forget = json!({"action":"forget","grant":second["grant"]});
    private(
        &control(&app, &cookies, &csrf, &forget).await,
        StatusCode::NO_CONTENT,
    );
    assert_eq!(sql(&f.url, &state), "0");
    assert_eq!(sql(&f.url, &count), "0");
    private(&send(&app, &cookies, packet).await, StatusCode::FORBIDDEN);
    private(
        &control(&app, &cookies, &csrf, &start).await,
        StatusCode::FORBIDDEN,
    );
    private(
        &control(&app, &cookies, &csrf, &another).await,
        StatusCode::FORBIDDEN,
    );
    sql(
        &f.url,
        &format!(
            "BEGIN; DELETE FROM flow_reading_sessions WHERE sid IN ({sid},{guest_sid});
             DELETE FROM reader_free_opened_editions WHERE chapter_id={chapter};
             DELETE FROM chapter_publications WHERE chapter_id={chapter};
             DELETE FROM chapter_versions WHERE chapter_id={chapter};
             DELETE FROM chapters WHERE id={chapter}; COMMIT"
        ),
    );
    f.cleanup().await;
    println!("FLOW_READING_ISSUER_OK automatic=true renewal=true replaced_denied=true erased=true");
}
