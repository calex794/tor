//! S034 acceptance: a real Chromium context confirms one chapter purchase,
//! reads its private S3 edition, then loses access after canonical revocation.
//! Only disposable tor_ci, loopback, test sessions and ephemeral CI fixtures.
use super::*;

pub(super) struct Fixture<'a> {
    pub book: i64,
    pub chapters: [(i64, i64); 2],
    pub buyers: [(i64, &'a str); 2],
    pub outsider_session: &'a str,
}

async fn verify(app: &Router, fixture: Fixture<'_>, probe: Option<Router>) {
    assert_eq!(env::var("TOR_PAID_CHECKOUT_ENABLED").as_deref(), Ok("1"));
    let temp = env::var("RUNNER_TEMP").expect("isolated CI temp directory");
    let fixture_path = Path::new(&temp).join("s034-contiguous-private-reader.json");
    let chapter_rows: Vec<Value> = fixture
        .chapters
        .iter()
        .map(|(id, version)| json!({"id": id, "version": version}))
        .collect();
    let buyer_rows: Vec<Value> = fixture
        .buyers
        .iter()
        .map(|(id, session)| json!({"id": id, "session": session}))
        .collect();
    // A second real router has independent in-memory quotas, but uses the
    // same PG rights, S3 and production request authentication.
    let probe_server = if let Some(probe) = probe {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            axum::serve(
                listener,
                probe.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .await
            .expect("S034 independent real HTTP grant probe");
        });
        Some((origin, task))
    } else {
        None
    };
    let payload = json!({
        "revocation_probe_origin": probe_server.as_ref().map(|(origin, _)| origin),
        "book_id": fixture.book,
        "chapters": chapter_rows,
        "buyers": buyer_rows,
        "outsider_session": fixture.outsider_session,
        "asset_object_id": asset_fixture::ASSET_OBJECT_ID,
    });
    // No cookies or bearer credentials in source control, artifacts or logs.
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options
        .open(&fixture_path)
        .expect("S034 ephemeral fixture must be a new file");
    file.write_all(payload.to_string().as_bytes()).unwrap();
    file.sync_all().unwrap();
    drop(file);

    // Unlike the separate reader JavaScript fixture, this is the LIVE Rust
    // Axum HTTP router: single checkout, grants and the paid reader.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:3098")
        .await
        .expect("S034 loopback port reserved for this CI test");
    let http = app.clone();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            http.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .expect("S034 real HTTP server");
    });
    let child_fixture = fixture_path.clone();
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/s034_single_paid_browser.cjs");
    assert!(script.is_file(), "S034 real Chromium script must exist");
    let started = std::time::Instant::now();
    let output = tokio::task::spawn_blocking(move || {
        Command::new("timeout")
            .args(["-k", "5s", "180s", "node"])
            .arg(script)
            .env("TOR_S034_REAL_BROWSER_FIXTURE", child_fixture)
            .output()
    })
    .await
    .expect("S034 Chromium runner thread");
    server.abort();
    let _ = server.await;
    let controlled = probe_server.is_some();
    if let Some((_, task)) = probe_server {
        task.abort();
        let _ = task.await;
    }
    std::fs::remove_file(&fixture_path).expect("remove temporary session fixture");

    let output = output.expect("S034 requires Linux timeout and Node/Chromium");
    assert!(
        output.status.success(),
        "S034 real buy-to-reader Chromium failed (exit {:?}): {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    println!(
        "CI_PAID_S034_BROWSER_SECONDS seconds={:.3}",
        started.elapsed().as_secs_f64()
    );
    let waits: Vec<_> = stdout
        .lines()
        .filter(|line| line.starts_with("CI_S034_REVOKED_GRANT_WAIT "))
        .collect();
    assert_eq!(waits.len(), 4, "two real grant denials for each buyer");
    for line in waits {
        if controlled {
            assert!(
                line.contains("retries=0 "),
                "isolated grant quota was not fresh"
            );
        }
        println!("{line}");
    }
    if controlled {
        for viewport in ["desktop", "mobile"] {
            let marker = format!("CI_S034_ISOLATED_REVOKED_GRANT_OK viewport={viewport}");
            assert!(stdout.lines().any(|line| line == marker));
            println!("{marker}");
        }
    }
    assert!(
        stdout.contains("S034 single Chromium PASS: desktop")
            && stdout.contains("S034 single Chromium PASS: mobile"),
        "both viewport acceptance runs must buy and then lose access after revocation"
    );
}

pub(super) async fn verify_new_buyers(
    (app, store, kek): (&Router, &S3PrivateStore, &Arc<ContentKek>),
    accounts: &PgAccounts,
    url: &str,
    book: i64,
    chapters: [(i64, i64); 2],
) {
    let (desktop, desktop_session) = user(accounts, "s034-single-desktop@tor-ci.example").await;
    let (mobile, mobile_session) = user(accounts, "s034-single-mobile@tor-ci.example").await;
    let (_, outsider_session) = user(accounts, "s065-outsider@tor-ci.example").await;
    pg(url, &format!("INSERT INTO reader_wallet_accounts(user_id,balance_minor,currency) VALUES({desktop},600,'RUB'),({mobile},600,'RUB')"));
    let probe = if env::var("TOR_CI_PAID_E2E_PROFILE").as_deref() == Ok("quick") {
        let catalog = PgCatalog::connect(url).await.unwrap();
        let pool = catalog.pool().clone();
        let reader = PgReader::new(pool.clone());
        let signer =
            PgPrivateDelivery::new(pool, store.clone(), kek.clone(), BUCKET.to_owned()).unwrap();
        Some(
            tor_web::router_with_postgres_reading_auth_paid_grants_browser(
                catalog,
                reader,
                accounts.clone(),
                false,
                ORIGIN.to_owned(),
                (Arc::new(signer), ENDPOINT.to_owned()),
                None,
            )
            .unwrap(),
        )
    } else {
        None
    };
    verify(
        app,
        Fixture {
            book,
            chapters,
            buyers: [(desktop, &desktop_session), (mobile, &mobile_session)],
            outsider_session: &outsider_session,
        },
        probe,
    )
    .await;
}
