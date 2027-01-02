//! Actual default-off server, committed opening, managed exit and restart.
use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};

#[path = "runtime/crash.rs"]
mod crash;
#[path = "runtime/direct.rs"]
mod direct;
#[path = "runtime/jitter.rs"]
mod jitter;
#[path = "runtime/scale.rs"]
mod scale;

const PUBLIC_ORIGIN: &str = "https://drop-u-runtime.example.invalid";
const PASSWORD: &str = "ci-only-drop-u-runtime-operator-password-0123456789";

struct Process(std::process::Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Process {
    fn alive(&mut self) {
        assert!(self.0.try_wait().unwrap().is_none(), "isolated TOR exited");
    }

    async fn stop(mut self) {
        assert!(Command::new("kill")
            .args(["-TERM", &self.0.id().to_string()])
            .status()
            .unwrap()
            .success());
        let status = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                if let Some(status) = self.0.try_wait().unwrap() {
                    break status;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("managed TOR shutdown");
        assert!(status.success());
    }
}

fn command(url: &str, enabled: bool) -> (Command, String) {
    assert_eq!(url, "postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci");
    assert_eq!(env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(env::var("TOR_TEST_S3_ENDPOINT").as_deref(), Ok(ENDPOINT));
    let local = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_tor-web"));
    cmd.env_clear()
        .env("DATABASE_URL", url)
        .env("TOR_AUTH_ENABLED", "1")
        .env("TOR_LISTEN_ADDR", local.to_string())
        .env("TOR_PUBLIC_ORIGIN", PUBLIC_ORIGIN)
        .env("TOR_PAID_GRANTS_ENABLED", "1")
        .env("TOR_PAID_AUTHOR_PUBLISH_ENABLED", "1")
        .env("TOR_PAID_AUTHOR_S3_ONLY_ENABLED", "1")
        .env("TOR_PAID_S3_BUCKET", STORE)
        .env("TOR_PAID_S3_PUBLIC_ORIGIN", ENDPOINT)
        .env("TOR_FREE_S3_BUCKET", STORE)
        .env("TOR_FREE_S3_PUBLIC_ORIGIN", ENDPOINT)
        .env("TOR_CONTENT_KEK_V1", URL_SAFE_NO_PAD.encode([0x83; 32]))
        .env("TOR_DROP_U_SELECTED_READER_ENABLED", "1")
        .env("TOR_SCHEDULED_RELEASE_WORKER_ENABLED", "0")
        .env("TOR_GUEST_PREFIX_WORKER_ENABLED", "1")
        .env("TOR_CHAPTER_SEO_WORKER_ENABLED", "1")
        .env("TOR_CHAPTER_SEO_RENDER_GENERATION", "1")
        .env("TOR_SEO_MODE", "public")
        .env("TOR_OBS_OPERATOR_PASSWORD", PASSWORD)
        .env("AWS_ENDPOINT_URL_S3", ENDPOINT)
        .env("AWS_REGION", "us-east-1")
        .env("AWS_EC2_METADATA_DISABLED", "true")
        .env(
            "AWS_ACCESS_KEY_ID",
            env::var("TOR_TEST_S3_ACCESS_KEY").unwrap(),
        )
        .env(
            "AWS_SECRET_ACCESS_KEY",
            env::var("TOR_TEST_S3_SECRET_KEY").unwrap(),
        )
        .stdout(std::process::Stdio::null());
    if enabled {
        // Exercise the real reduced profile, not a manually wired router.
        cmd.env("TOR_DROP_U_SCHEDULED_TARIFF_ENABLED", "1")
            .env_remove("TOR_PAID_AUTHOR_PUBLISH_ENABLED")
            .env_remove("TOR_GUEST_PREFIX_WORKER_ENABLED")
            .env_remove("TOR_CHAPTER_SEO_WORKER_ENABLED");
    }
    (cmd, format!("http://{local}"))
}

async fn start(mut cmd: Command, origin: &str, http: &reqwest::Client) -> Process {
    let mut process = Process(cmd.spawn().unwrap());
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            process.alive();
            if http
                .get(format!("{origin}/readyz"))
                .send()
                .await
                .is_ok_and(|response| response.status() == StatusCode::OK)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("isolated selected TOR must become ready");
    process
}

async fn rejected(url: &str) {
    for worker in [
        "TOR_CHAPTER_SEO_WORKER_ENABLED",
        "TOR_GUEST_PREFIX_WORKER_ENABLED",
    ] {
        let (mut cmd, _) = command(url, true);
        let mut process = Process(
            cmd.env(worker, "0")
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let status = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                if let Some(status) = process.0.try_wait().unwrap() {
                    break status;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("incomplete tariff runtime must reject startup");
        let mut reason = String::new();
        std::io::Read::read_to_string(&mut process.0.stderr.take().unwrap(), &mut reason).unwrap();
        assert!(!status.success());
        assert!(reason.contains(
            "DROP-U tariff worker requires prepared guest-prefix and chapter SEO workers"
        ));
    }
}

async fn operator_row(http: &reqwest::Client, origin: &str) -> String {
    let response = http
        .get(format!("{origin}/ops/overview"))
        .basic_auth("operator", Some(PASSWORD))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.text().await.unwrap();
    body.split_once("<div data-worker=\"scheduled-tariff\">")
        .unwrap()
        .1
        .split_once("</div>")
        .unwrap()
        .0
        .to_owned()
}

async fn wait_for(process: &mut Process, fixture: &Fixture<'_>, expected: &str) {
    tokio::time::timeout(Duration::from_secs(75), async {
        loop {
            process.alive();
            if fixture.counters() == expected {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .expect("actual tariff worker must commit expected progress");
}

async fn assert_body(http: &reqwest::Client, origin: &str, candidate: &TariffCandidate) {
    let id = candidate.pinned.chapter_id.get();
    let response = http
        .get(format!(
            "{origin}/api/v1/chapters/{id}/free-grant?format=source"
        ))
        .header(header::ORIGIN, PUBLIC_ORIGIN)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.text().await.unwrap(),
        "Exact scheduled encrypted text"
    );
}

fn expire(fixture: &Fixture<'_>, claim: &PaidOpeningSlotClaim) {
    pg(
        fixture.url,
        &format!(
            "UPDATE book_paid_free_opening_slots SET lease_expires_at=clock_timestamp()-INTERVAL '1 second'
             WHERE book_id={} AND policy_revision={}
               AND target_at=to_timestamp({}::double precision) AND closed_at IS NULL",
            fixture.book, claim.policy_revision, claim.target_unix
        ),
    );
}

async fn witness(
    fixture: &Fixture<'_>,
    claim: &PaidOpeningSlotClaim,
    first: &TariffCandidate,
    second: &TariffCandidate,
) {
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let id = second.pinned.chapter_id.get();
    pg(
        fixture.url,
        &format!("UPDATE chapters SET admin_hold=true WHERE id={id}"),
    );
    expire(fixture, claim);
    rejected(fixture.url).await;
    assert_eq!(fixture.counters(), "2|0|f|0|0|2");

    // A public hybrid transport alone must not enable scheduled openings.
    let (mut cmd, origin) = command(fixture.url, false);
    cmd.env("TOR_DIRECT_SINGLE_READER_ENABLED", "1");
    let mut process = start(cmd, &origin, &http).await;
    assert!(operator_row(&http, &origin)
        .await
        .contains("Отключён настройкой"));
    tokio::time::sleep(Duration::from_secs(17)).await;
    process.alive();
    assert_eq!(fixture.counters(), "2|0|f|0|0|2");
    process.stop().await;

    let (cmd, origin) = command(fixture.url, true);
    let mut process = start(cmd, &origin, &http).await;
    wait_for(&mut process, fixture, "1|1|f|1|0|2").await;
    assert_body(&http, &origin, first).await;
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let row = operator_row(&http, &origin).await;
            assert!(row.contains("Запущен в текущем процессе"));
            if row.contains("Циклы с продвижением</dt><dd>1</dd>") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("actual completed worker cycle must be observable");
    process.stop().await;
    fixture.assert_opened(first).await;
    assert_eq!(fixture.counters(), "1|1|f|1|0|2");
    let epoch = scalar(
        fixture.url,
        &format!(
            "SELECT claim_epoch FROM book_paid_free_opening_slots WHERE book_id={}",
            fixture.book
        ),
    );

    // A controlled clock witness, not a claim that the lease elapsed naturally.
    pg(
        fixture.url,
        &format!("UPDATE chapters SET admin_hold=false WHERE id={id}"),
    );
    assert_eq!(fixture.candidate(second.pinned).await, *second);
    expire(fixture, claim);
    // Resume the same claimed occurrence after a transport-only restart.
    let (mut cmd, origin) = command(fixture.url, true);
    cmd.env("TOR_DIRECT_SINGLE_READER_ENABLED", "1");
    let mut process = start(cmd, &origin, &http).await;
    wait_for(&mut process, fixture, "0|2|t|2|0|2").await;
    assert_body(&http, &origin, first).await;
    assert_body(&http, &origin, second).await;
    direct::verify(&http, &origin, first).await;
    direct::verify(&http, &origin, second).await;
    process.stop().await;
    fixture.assert_opened(first).await;
    fixture.assert_opened(second).await;
    assert_eq!(fixture.counters(), "0|2|t|2|0|2");
    assert_eq!(
        scalar(
            fixture.url,
            &format!(
                "SELECT claim_epoch FROM book_paid_free_opening_slots WHERE book_id={}",
                fixture.book
            ),
        ),
        epoch + 1
    );
}

pub(super) async fn verify(
    url: &str,
    (owner, session): (i64, &str),
    (store, kek): (&S3PrivateStore, &Arc<ContentKek>),
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let book = scalar(
        url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:drop-u-tariff-process','ru','Managed tariff process','public',{owner},'basic') RETURNING id"
        ),
    );
    let reads = Arc::new(AtomicUsize::new(0));
    let failed_reads = Arc::new(AtomicUsize::new(0));
    let fixture = Fixture {
        url,
        book,
        owner,
        books: PgPaidStorage::new(catalog.pool()),
        source: source(&catalog, store, kek, false, reads.clone()),
        failed: source(&catalog, store, kek, true, failed_reads.clone()),
        catalog,
        reads,
        failed_reads,
    };
    let first = publish(&fixture, store, kek, 1).await;
    let second = publish(&fixture, store, kek, 2).await;
    let claim = prepare_book(url, &fixture.catalog, book, session, 2).await;
    Box::pin(witness(&fixture, &claim, &first, &second)).await;
    println!("DROP_U_TARIFF_SCHEDULED_PROCESS_RESTART_OK");
    println!("DIRECT_SCHEDULED_TARIFF_SAME_EDITION_OK");
    Box::pin(crash::verify(url, (owner, session), (store, kek))).await;
    if env::var("TOR_CI_DROP_U_READER_LOAD").as_deref() == Ok("1") {
        Box::pin(jitter::verify(
            &fixture,
            session,
            (store, kek),
            [&first, &second],
        ))
        .await;
        Box::pin(scale::verify(
            &fixture,
            session,
            (store, kek),
            [&first, &second],
        ))
        .await;
    }
}
