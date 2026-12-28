//! S3-34 / I-11: loss-and-restore exercise for a purchased historical V1.
//! Only GitHub Actions' disposable PostgreSQL and loopback private MinIO.
#![cfg(feature = "s3-paid")]

use aws_sdk_s3::{
    config::{retry::RetryConfig, BehaviorVersion, Credentials, Region},
    primitives::ByteStream,
    Client,
};
use axum::{
    body::{to_bytes, Body},
    http::{header, StatusCode},
    response::Response,
};
use serde_json::{json, Value};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::{
    env, fs, fs::OpenOptions, io::Write, num::NonZeroU32, path::PathBuf, process::Command,
    sync::Arc,
};
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, hash_password, session_token_digest},
};
use tor_books::repositories::{
    paid_storage::{PaidPublication, PgPaidStorage},
    PgCatalog,
};
use tor_commerce::{
    domain::money::{CheckoutRepository, IdempotencyKey, MoneyMinor, PurchaseCommand, WalletId},
    repositories::checkout::PgCheckout,
};
use tor_contracts::paid_delivery::{ChapterVersionRef, ObjectId, ObjectRef, PositiveId};
use tor_reading::repositories::PgReader;
use tor_storage::{
    repositories::{
        paid_delivery::PgPrivateDelivery, registry::PgStorageRegistry, s3::S3PrivateStore,
    },
    services::{
        crypto::{
            seal_chapter, seal_chapter_with_keyring, sha256_bytes, ContentKek, ContentKeyring,
            CryptoError,
        },
        provider::{upload_and_verify, PrivateObjectStore},
    },
};

const ENDPOINT: &str = "http://127.0.0.1:9000";
const BUCKET: &str = "tor-private-chapter-ci";
const BACKUP_BUCKET: &str = "tor-s334-backup-ci";
const ID: &str = "f0c0e034-2026-4034-8034-000000000134";
const MARKDOWN: &str = "S334 купленная редакция V1: А😀Б и 第二章";
const ID_V2: &str = "f0c0e034-2026-4034-8034-000000000234";
const MARKDOWN_V2: &str = "S334 вторая купленная редакция под ключом V2";
const SOURCE: &str = "postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci";
const RESTORED: &str = "postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_s334_restore_ci";
const PHYSICAL_RESTORED: &str = "postgresql://tor_app@127.0.0.1:15436/tor_ci";

fn require_disposable_ci() {
    assert_eq!(env::var("GITHUB_ACTIONS").unwrap(), "true");
    assert_eq!(env::var("TOR_TEST_S3_ENDPOINT").unwrap(), ENDPOINT);
    assert_eq!(
        env::var("TOR_TEST_S3_ACCESS_KEY").unwrap(),
        "tor-chapter-ci-user"
    );
    assert_eq!(
        env::var("TOR_TEST_S3_SECRET_KEY").unwrap(),
        "tor-chapter-ci-secret-only"
    );
}

fn require_ci(restored: bool) -> &'static str {
    require_disposable_ci();
    let url = env::var(if restored {
        "S334_RESTORED_DATABASE_URL"
    } else {
        "TEST_DATABASE_URL"
    })
    .unwrap();
    let expected = if restored { RESTORED } else { SOURCE };
    assert_eq!(url, expected, "forbid production database in recovery test");
    expected
}

fn require_physical_ci() -> &'static str {
    require_disposable_ci();
    assert_eq!(
        env::var("TOR_I11_DISPOSABLE_CONTAINER").as_deref(),
        Ok("yes")
    );
    assert!(std::path::Path::new("/.dockerenv").is_file());
    let work = PathBuf::from(env::var("RUNNER_TEMP").unwrap());
    assert_eq!(work.parent(), Some(std::path::Path::new("/tmp")));
    let suffix = work
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix("tor-i11-pitr."))
        .unwrap();
    assert_eq!(suffix.len(), 8);
    assert!(suffix.bytes().all(|c| c.is_ascii_alphanumeric()));
    assert!(work.is_dir());
    assert_eq!(
        env::var("S334_PHYSICAL_DATABASE_URL").as_deref(),
        Ok(PHYSICAL_RESTORED)
    );
    PHYSICAL_RESTORED
}

fn ci_file(name: &str) -> PathBuf {
    let runner = PathBuf::from(env::var("RUNNER_TEMP").expect("CI temporary directory"));
    assert!(runner.is_absolute());
    runner.join(name)
}

fn key() -> Arc<ContentKek> {
    let data = fs::read(ci_file("s334-content-kek.bin")).expect("offline KEK must survive");
    let bytes: [u8; 32] = data.try_into().expect("KEK is exactly 32 bytes");
    Arc::new(ContentKek::from_bytes(bytes))
}

fn key_v2() -> Arc<ContentKek> {
    let data = fs::read(ci_file("s334-content-kek-v2.bin")).expect("offline V2 KEK must survive");
    let bytes: [u8; 32] = data.try_into().expect("V2 KEK is exactly 32 bytes");
    Arc::new(ContentKek::from_bytes(bytes))
}

fn client() -> Client {
    client_at(ENDPOINT)
}

// The second endpoint is a deliberately unbound loopback port. Never probe
// arbitrary hosts or use production credentials in the outage regression.
fn client_at(endpoint: &str) -> Client {
    assert!(endpoint == ENDPOINT || endpoint == "http://127.0.0.1:1");
    let config = aws_sdk_s3::Config::builder()
        .behavior_version(BehaviorVersion::latest())
        .region(Region::new("us-east-1"))
        .credentials_provider(Credentials::new(
            env::var("TOR_TEST_S3_ACCESS_KEY").unwrap(),
            env::var("TOR_TEST_S3_SECRET_KEY").unwrap(),
            None,
            None,
            "s334-loopback-only",
        ))
        .endpoint_url(endpoint)
        .force_path_style(true)
        .retry_config(RetryConfig::standard().with_max_attempts(1))
        .build();
    Client::from_conf(config)
}

async fn register(accounts: &PgAccounts, email: &str) -> (i64, String) {
    let session = generate_session_token();
    let hash = hash_password("S334IsolationOnly2026SecurePassword").unwrap();
    let id = accounts
        .register_with_session(
            email,
            "S334 recovery",
            &hash,
            &session_token_digest(&session),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    (id, session)
}

struct GrantServer {
    origin: String,
    client: reqwest::Client,
    task: tokio::task::JoinHandle<()>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    catalog: PgCatalog,
}

impl GrantServer {
    async fn shutdown(mut self) {
        let stop = self.stop.take().expect("one shutdown per test router");
        let _ = stop.send(());
        tokio::time::timeout(std::time::Duration::from_secs(10), &mut self.task)
            .await
            .expect("test HTTP server did not stop")
            .expect("test HTTP server failed");
        let pool = self.catalog.pool();
        tokio::time::timeout(std::time::Duration::from_secs(10), pool.close())
            .await
            .expect("test PostgreSQL pool did not close");
        assert!(pool.is_closed());
        assert_eq!(pool.size(), 0);
    }
}

impl Drop for GrantServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn grant(
    app: &GrantServer,
    chapter: i64,
    session: Option<&str>,
    csrf: Option<&str>,
    body: &str,
) -> Response {
    let mut req = app
        .client
        .post(format!(
            "{}/api/v1/reader/chapters/{chapter}/delivery-grants",
            app.origin
        ))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ORIGIN, app.origin.as_str());
    if let Some(session) = session {
        req = req.header(
            header::COOKIE,
            format!(
                "tor-dev-session={session}; tor-dev-csrf={}",
                csrf.unwrap_or("A")
            ),
        );
    }
    if let Some(csrf) = csrf {
        req = req.header("x-csrf-token", csrf);
    }
    let mut received = req.body(body.to_owned()).send().await.unwrap();
    let status = received.status();
    let headers = received.headers().clone();
    let mut bytes = Vec::new();
    loop {
        let next = received.chunk().await.unwrap();
        let Some(chunk) = next else {
            break;
        };
        assert!(bytes.len() + chunk.len() <= 8192);
        bytes.extend_from_slice(&chunk);
    }
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = status;
    *response.headers_mut() = headers;
    response
}

async fn app(url: &str, client: Client, kek: Arc<ContentKek>) -> GrantServer {
    app_with_keyring(url, client, ContentKeyring::v1_only(kek)).await
}

async fn app_with_keyring(url: &str, client: Client, keyring: ContentKeyring) -> GrantServer {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let pool = catalog.pool();
    let reader = PgReader::new(pool.clone());
    let accounts = PgAccounts::from_pool(pool.clone());
    let store = S3PrivateStore::new(client, BUCKET.to_owned()).unwrap();
    let signer =
        PgPrivateDelivery::with_keyring(pool, store, Arc::new(keyring), BUCKET.to_owned()).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let router = tor_web::router_with_postgres_reading_auth_paid_grants(
        catalog.clone(),
        reader,
        accounts,
        false,
        origin.clone(),
        Arc::new(signer),
        None,
    );
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                let _ = stopped.await;
            })
            .await
            .unwrap();
    });
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .unwrap();
    GrantServer {
        origin,
        client,
        task,
        stop: Some(stop),
        catalog,
    }
}

async fn decoded(response: Response) -> Value {
    serde_json::from_slice(&to_bytes(response.into_body(), 8192).await.unwrap()).unwrap()
}

fn save_json(path: PathBuf, value: &Value) {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(path).unwrap();
    file.write_all(value.to_string().as_bytes()).unwrap();
    file.sync_all().unwrap();
}

fn state() -> Value {
    serde_json::from_slice(&fs::read(ci_file("s334-state.json")).unwrap()).unwrap()
}

fn pg(url: &str, sql: &str) -> String {
    if url == PHYSICAL_RESTORED {
        assert_eq!(url, require_physical_ci());
    } else {
        assert!(url == SOURCE || url == RESTORED, "production SQL forbidden");
    }
    let output = Command::new("psql")
        .args([
            "-X",
            "-A",
            "-t",
            "-q",
            "-v",
            "ON_ERROR_STOP=1",
            "--dbname",
            url,
            "--command",
            sql,
        ])
        .output()
        .expect("CI PostgreSQL client required");
    assert!(
        output.status.success(),
        "disposable PostgreSQL fixture operation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn scalar(url: &str, sql: &str) -> i64 {
    pg(url, sql).parse().expect("one PG integer")
}

#[tokio::test]
#[ignore = "isolated GitHub Actions tor_ci + MinIO only"]
async fn s3_34_seed_paid_v1_and_publish_v2() {
    let url = require_ci(false);
    let c = client();
    c.create_bucket().bucket(BUCKET).send().await.unwrap();
    let kek = key();
    let catalog = PgCatalog::connect(url).await.unwrap();
    let pool = catalog.pool();
    let accounts = PgAccounts::from_pool(pool.clone());
    let (author, _) = register(&accounts, "s334-author@tor-ci.example").await;
    let (buyer, buyer_cookie) = register(&accounts, "s334-buyer@tor-ci.example").await;
    let (buyer_v2, buyer_v2_cookie) = register(&accounts, "s334-buyer-v2@tor-ci.example").await;
    let (_stranger, stranger_cookie) = register(&accounts, "s334-stranger@tor-ci.example").await;
    let csrf = generate_session_token();

    pg(
        url,
        &format!(
            "INSERT INTO reader_wallet_accounts(user_id,balance_minor,currency)
             VALUES({buyer},600,'RUB'),({buyer_v2},600,'RUB')"
        ),
    );
    let book = scalar(
        url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:s334-paid-restore','ru','S334 paid V1 recovery','public',{author},'basic')
             RETURNING id"
        ),
    );
    // Explicit CI-only D-08 terms; never infer or enable a production rate.
    pg(
        url,
        &format!(
            "INSERT INTO finance_revenue_terms
             (book_id,policy_version,platform_fee_bps,refund_policy_version,refund_window_seconds)
             VALUES({book},'ci-s334-finance-v1',2000,'ci-s334-refund-7d-v1',604800);
             INSERT INTO finance_revenue_term_states(book_id,policy_version)
             VALUES({book},'ci-s334-finance-v1')"
        ),
    );
    let chapter = scalar(
        url,
        &format!(
            "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
             VALUES({book},1,'S334 encrypted chapter','public','paid',175) RETURNING id"
        ),
    );
    let escaped = MARKDOWN.replace('\'', "''");
    let v1 = scalar(
        url,
        &format!(
            "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
             VALUES({chapter},1,'{escaped}') RETURNING id"
        ),
    );
    pg(
        url,
        &format!(
            "INSERT INTO chapter_publications(chapter_id,version_id)
             VALUES({chapter},{v1})"
        ),
    );

    let pinned = ChapterVersionRef {
        chapter_id: PositiveId::new(chapter).unwrap(),
        version_id: PositiveId::new(v1).unwrap(),
    };
    let object_id = ObjectId::parse(ID).unwrap();
    let sealed = seal_chapter(pinned, object_id.clone(), MARKDOWN, &kek).unwrap();
    let store = S3PrivateStore::new(c.clone(), BUCKET.to_owned()).unwrap();
    let registry = PgStorageRegistry::new(pool.clone());
    let reference = registry
        .reserve_pending(&sealed, &kek, BUCKET)
        .await
        .unwrap();
    let receipt = upload_and_verify(&store, &reference, &sealed.ciphertext)
        .await
        .unwrap();
    registry.mark_ready(&receipt).await.unwrap();
    PgPaidStorage::new(pool.clone())
        .attach_verified_and_publish(
            author,
            book,
            pinned,
            &object_id,
            PaidPublication::KeepCurrent,
        )
        .await
        .unwrap();
    let purchase = PgCheckout::new(pool.clone())
        .with_creator_posting(true)
        .checkout_once(
            &PurchaseCommand::new(
                PositiveId::new(buyer).unwrap(),
                WalletId::new(buyer).unwrap(),
                pinned,
                MoneyMinor::new(175).unwrap(),
                IdempotencyKey::parse(&format!("{}4", "S".repeat(42))).unwrap(),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    let v2 = scalar(
        url,
        &format!(
            "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
             VALUES({chapter},2,'{MARKDOWN_V2}') RETURNING id"
        ),
    );
    pg(
        url,
        &format!("UPDATE chapter_publications SET version_id={v2} WHERE chapter_id={chapter}"),
    );
    // A second buyer purchases the new edition encrypted with independent KEK V2.
    let pinned_v2 = ChapterVersionRef {
        chapter_id: PositiveId::new(chapter).unwrap(),
        version_id: PositiveId::new(v2).unwrap(),
    };
    let object_v2 = ObjectId::parse(ID_V2).unwrap();
    let keyring = ContentKeyring::with_v2(kek.clone(), key_v2())
        .unwrap()
        .with_active_id("content-kek-v2")
        .unwrap();
    let sealed_v2 =
        seal_chapter_with_keyring(pinned_v2, object_v2.clone(), MARKDOWN_V2, &keyring).unwrap();
    let reference_v2 = registry
        .reserve_pending_with_keyring(&sealed_v2, &keyring, BUCKET)
        .await
        .unwrap();
    let receipt_v2 = upload_and_verify(&store, &reference_v2, &sealed_v2.ciphertext)
        .await
        .unwrap();
    registry.mark_ready(&receipt_v2).await.unwrap();
    PgPaidStorage::new(pool.clone())
        .attach_verified_and_publish(
            author,
            book,
            pinned_v2,
            &object_v2,
            PaidPublication::KeepCurrent,
        )
        .await
        .unwrap();
    let purchase_v2 = PgCheckout::new(pool.clone())
        .with_creator_posting(true)
        .checkout_once(
            &PurchaseCommand::new(
                PositiveId::new(buyer_v2).unwrap(),
                WalletId::new(buyer_v2).unwrap(),
                pinned_v2,
                MoneyMinor::new(175).unwrap(),
                IdempotencyKey::parse(&format!("{}8", "S".repeat(42))).unwrap(),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    pg(
        url,
        &format!("UPDATE books SET visibility='draft' WHERE id={book}"),
    );
    pg(
        url,
        &format!("UPDATE chapters SET visibility='draft' WHERE id={chapter}"),
    );

    // Roll the active writer back to V1, keeping V2 available for reading.
    let reader_keys = ContentKeyring::with_v2(kek, key_v2()).unwrap();
    let a = app_with_keyring(url, c, reader_keys).await;
    let response = grant(&a, chapter, Some(&buyer_cookie), Some(&csrf), "{}").await;
    assert_eq!(response.status(), StatusCode::OK);
    let grant_data = decoded(response).await;
    assert_eq!(grant_data["version_id"], v1.to_string());
    assert!(!grant_data.to_string().contains(MARKDOWN));
    let response_v2 = grant(&a, chapter, Some(&buyer_v2_cookie), Some(&csrf), "{}").await;
    assert_eq!(response_v2.status(), StatusCode::OK);
    let grant_v2 = decoded(response_v2).await;
    assert_eq!(grant_v2["version_id"], v2.to_string());
    assert!(!grant_v2.to_string().contains(MARKDOWN_V2));
    assert_eq!(
        grant(&a, chapter, Some(&stranger_cookie), Some(&csrf), "{}")
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT s.state FROM storage_objects s
                 JOIN chapter_versions v ON v.storage_object_id=s.id WHERE v.id={v1}"
            ),
        ),
        "attached"
    );
    save_json(
        ci_file("s334-state.json"),
        &json!({
            "chapter_id": chapter,
            "v1_id": v1,
            "v2_id": v2,
            "purchase_id": purchase.purchase_id.get(),
            "purchase_v2_id": purchase_v2.purchase_id.get(),
            "buyer_v2_cookie": buyer_v2_cookie,
            "sha256_ciphertext_v2": hex::encode(reference_v2.sha256_ciphertext),
            "buyer_cookie": buyer_cookie,
            "stranger_cookie": stranger_cookie,
            "csrf": csrf,
            "sha256_ciphertext": hex::encode(reference.sha256_ciphertext),
        }),
    );
    a.shutdown().await;
    pool.close().await;
}

async fn restore_object(url: &str, c: &Client, id: &str, digest: &str) {
    let backup_key = format!("s334/private/chapter-versions/{id}.enc");
    let response = c
        .get_object()
        .bucket(BACKUP_BUCKET)
        .key(&backup_key)
        .send()
        .await
        .unwrap();
    let bytes = response.body.collect().await.unwrap().into_bytes().to_vec();
    assert_eq!(hex::encode(sha256_bytes(&bytes)), digest);
    let size = scalar(
        url,
        &format!("SELECT size_bytes FROM storage_objects WHERE id='{id}'::uuid"),
    );
    let reference = ObjectRef::new(
        ObjectId::parse(id).unwrap(),
        tor_contracts::paid_delivery::EncryptedObjectKind::Chapter,
        sha256_bytes(&bytes),
        size.try_into().unwrap(),
    )
    .unwrap();
    c.put_object()
        .bucket(BUCKET)
        .key(format!("private/chapter-versions/{id}.enc"))
        .content_type("application/octet-stream")
        .metadata("sha256", digest)
        .if_none_match("*")
        .body(ByteStream::from(bytes))
        .send()
        .await
        .unwrap();
    let store = S3PrivateStore::new((*c).clone(), BUCKET.to_owned()).unwrap();
    assert!(store.get_verified(&reference).await.is_ok());
}

#[tokio::test]
#[ignore = "isolated GitHub Actions restored DB and MinIO only"]
async fn s3_34_verify_restored_paid_v1_and_rejected_keys() {
    verify_restored_paid(require_ci(true), true).await;
}

fn verified_physical_target() -> &'static str {
    let url = require_physical_ci();
    // The parent PITR script checks data_directory, archive_mode and
    // listen_addresses as postgres. Do not give tor_app read-all-settings.
    // Independently bind the app-role connection to the local restored
    // postmaster using its PID file and the actual TCP/database identity.
    let expected = PathBuf::from(env::var("RUNNER_TEMP").unwrap()).join("app-restored");
    let pid_file = fs::read_to_string(expected.join("postmaster.pid")).unwrap();
    let mut fields = pid_file.lines();
    assert!(fields.next().unwrap().parse::<u32>().unwrap() > 0);
    assert_eq!(fields.next(), expected.to_str());
    assert!(fields.next().unwrap().parse::<u64>().unwrap() > 0);
    assert_eq!(fields.next(), Some("15436"));
    assert_eq!(
        pg(
            url,
            "SELECT current_user='tor_app' AND current_database()='tor_ci' \
             AND NOT pg_is_in_recovery() \
             AND inet_server_addr()='127.0.0.1'::inet AND inet_server_port()=15436 \
             AND current_setting('is_superuser')='off' \
             AND NOT pg_has_role(current_user,'pg_read_all_settings','MEMBER')"
        ),
        "t"
    );
    url
}

#[tokio::test]
#[ignore = "requires the isolated promoted I-11 physical PITR fixture"]
async fn s3_34_verify_physical_paid_v1_and_rejected_keys() {
    verify_restored_paid(verified_physical_target(), false).await;
    println!("I11_S334_PHYSICAL_PAID_HTTP_OK");
}

#[tokio::test]
#[ignore = "only after physical WebCrypto and unchanged-ledger acceptance"]
async fn s3_34_verify_physical_paid_revocations_after_witness() {
    let url = verified_physical_target();
    let keyring = ContentKeyring::with_v2(key(), key_v2()).unwrap();
    let server = app_with_keyring(url, client(), keyring).await;
    verify_post_restore_revocations(url, &server).await;
    server.shutdown().await;
    println!("I11_S334_PHYSICAL_PAID_REVOCATIONS_OK");
}

async fn verify_restored_paid(url: &str, revoke_after_grants: bool) {
    let snapshot = state();
    let chapter = snapshot["chapter_id"].as_i64().unwrap();
    let v1 = snapshot["v1_id"].as_i64().unwrap();
    let v2 = snapshot["v2_id"].as_i64().unwrap();
    let buyer = snapshot["buyer_cookie"].as_str().unwrap();
    let buyer_v2 = snapshot["buyer_v2_cookie"].as_str().unwrap();
    let purchase_v2_id = snapshot["purchase_v2_id"].as_i64().unwrap();
    let digest_v2 = snapshot["sha256_ciphertext_v2"].as_str().unwrap();
    let stranger = snapshot["stranger_cookie"].as_str().unwrap();
    let csrf = snapshot["csrf"].as_str().unwrap();
    let purchase_id = snapshot["purchase_id"].as_i64().unwrap();
    let digest = snapshot["sha256_ciphertext"].as_str().unwrap();
    let c = client();
    let kek = key();

    let restored = scalar(
        url,
        &format!(
            "SELECT id FROM chapter_versions WHERE id={v1} AND storage_object_id='{ID}'::uuid"
        ),
    );
    assert_eq!(restored, v1);
    assert_eq!(
        scalar(
            url,
            &format!(
                "SELECT v.id FROM chapter_versions v JOIN storage_objects s ON s.id=v.storage_object_id
                 WHERE v.id={v2} AND s.id='{ID_V2}'::uuid AND s.kek_id='content-kek-v2' AND s.state='attached'"
            ),
        ),
        v2
    );
    let current = scalar(
        url,
        &format!("SELECT version_id FROM chapter_publications WHERE chapter_id={chapter}"),
    );
    assert_eq!(
        current, v2,
        "restored published V2 must not erase bought V1"
    );

    // The original S3 object was deleted after backup. Restored PostgreSQL
    // and an intact KEK cannot sign or authorize absent ciphertext.
    let missing = app(url, c.clone(), key()).await;
    assert_eq!(
        grant(&missing, chapter, Some(buyer), Some(csrf), "{}")
            .await
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );

    missing.shutdown().await;

    let reader_keys = ContentKeyring::with_v2(kek.clone(), key_v2()).unwrap();
    let missing_v2 = app_with_keyring(url, c.clone(), reader_keys).await;
    assert_eq!(
        grant(&missing_v2, chapter, Some(buyer_v2), Some(csrf), "{}")
            .await
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    missing_v2.shutdown().await;
    restore_object(url, &c, ID, digest).await;
    restore_object(url, &c, ID_V2, digest_v2).await;
    let missing_key_v2 = app(url, c.clone(), kek.clone()).await;
    let incorrect = Arc::new(ContentKek::from_bytes([99_u8; 32]));
    let reader_keys = ContentKeyring::with_v2(kek.clone(), incorrect).unwrap();
    let wrong_key_v2 = app_with_keyring(url, c.clone(), reader_keys).await;
    for incomplete in [&missing_key_v2, &wrong_key_v2] {
        assert_eq!(
            grant(incomplete, chapter, Some(buyer_v2), Some(csrf), "{}")
                .await
                .status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        let old = grant(incomplete, chapter, Some(buyer), Some(csrf), "{}").await;
        assert_eq!(old.status(), StatusCode::OK);
        assert_eq!(decoded(old).await["version_id"], v1.to_string());
    }

    missing_key_v2.shutdown().await;
    wrong_key_v2.shutdown().await;

    // RET-02c: simulate a transport-level S3 outage *after* restoring the
    // exact purchased V1. A live purchase and intact KEK must not bypass HEAD;
    // once the provider returns, the same buyer must regain V1, never V2.
    let unavailable = app(url, client_at("http://127.0.0.1:1"), key()).await;
    let denied = tokio::time::timeout(
        std::time::Duration::from_secs(15),
        grant(&unavailable, chapter, Some(buyer), Some(csrf), "{}"),
    )
    .await
    .expect("a refused loopback provider must fail within the bounded timeout");
    assert_eq!(
        denied.status(),
        StatusCode::SERVICE_UNAVAILABLE,
        "an unreachable S3 endpoint cannot produce a historical paid V1 grant"
    );
    assert_eq!(
        scalar(
            url,
            &format!(
                "SELECT count(*) FROM chapter_purchase_revocations
                 WHERE purchase_id={purchase_id}"
            )
        ),
        0,
        "provider outage does not revoke or refund a durable purchase"
    );

    unavailable.shutdown().await;

    // The external recovery KEK must be supplied independently of the DB
    // and S3 data. Missing/wrong KEK fails closed, never exposes a V1 grant.
    assert!(matches!(
        ContentKek::from_environment(),
        Err(CryptoError::UnavailableKey)
    ));
    let wrong = app(
        url,
        c.clone(),
        Arc::new(ContentKek::from_bytes([99_u8; 32])),
    )
    .await;
    assert_eq!(
        grant(&wrong, chapter, Some(buyer), Some(csrf), "{}")
            .await
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );

    wrong.shutdown().await;
    println!("DEPLOY07C_MISSING_WRONG_KEYS_AND_PROVIDER_DENIED");
    let reader_keys = ContentKeyring::with_v2(kek, key_v2()).unwrap();
    let correct = app_with_keyring(url, c, reader_keys).await;
    assert_eq!(
        grant(&correct, chapter, None, None, "{}").await.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        grant(&correct, chapter, Some(stranger), Some(csrf), "{}")
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        grant(
            &correct,
            chapter,
            Some(stranger),
            Some(csrf),
            &json!({"purchase_id":purchase_id.to_string()}).to_string(),
        )
        .await
        .status(),
        StatusCode::FORBIDDEN,
        "a stolen purchase ID cannot grant a V1 after disaster recovery"
    );
    // Both buyers have a legitimate right, but only to their own purchased
    // version. A valid session and a different real purchase ID cannot swap it.
    for (actor, other_purchase) in [(buyer, purchase_v2_id), (buyer_v2, purchase_id)] {
        assert_eq!(
            grant(
                &correct,
                chapter,
                Some(actor),
                Some(csrf),
                &json!({"purchase_id":other_purchase.to_string()}).to_string(),
            )
            .await
            .status(),
            StatusCode::FORBIDDEN,
        );
    }
    println!("DEPLOY07C_CROSS_PURCHASE_AND_ANONYMOUS_DENIED");
    let accepted = grant(&correct, chapter, Some(buyer), Some(csrf), "{}").await;
    assert_eq!(accepted.status(), StatusCode::OK);
    assert_eq!(
        accepted.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    let authorized = decoded(accepted).await;
    assert_eq!(authorized["version_id"], v1.to_string());
    assert_eq!(authorized["content"]["object_sha256"], digest);
    assert!(!authorized.to_string().contains(MARKDOWN));
    save_json(
        ci_file("s334-webcrypto.json"),
        &json!({
            "grant": authorized,
            "purchased_version_id": v1.to_string(),
            "expected_markdown": MARKDOWN,
        }),
    );

    let accepted_v2 = grant(&correct, chapter, Some(buyer_v2), Some(csrf), "{}").await;
    assert_eq!(accepted_v2.status(), StatusCode::OK);
    assert_eq!(
        accepted_v2.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    let authorized_v2 = decoded(accepted_v2).await;
    assert_eq!(authorized_v2["version_id"], v2.to_string());
    assert_eq!(authorized_v2["content"]["object_sha256"], digest_v2);
    assert!(!authorized_v2.to_string().contains(MARKDOWN_V2));
    save_json(
        ci_file("s334-webcrypto-v2.json"),
        &json!({
            "grant": authorized_v2,
            "purchased_version_id": v2.to_string(),
            "expected_markdown": MARKDOWN_V2,
        }),
    );

    if revoke_after_grants {
        verify_post_restore_revocations(url, &correct).await;
    }
    correct.shutdown().await;
}

async fn verify_post_restore_revocations(url: &str, correct: &GrantServer) {
    let snapshot = state();
    let chapter = snapshot["chapter_id"].as_i64().unwrap();
    let buyer = snapshot["buyer_cookie"].as_str().unwrap();
    let buyer_v2 = snapshot["buyer_v2_cookie"].as_str().unwrap();
    let csrf = snapshot["csrf"].as_str().unwrap();
    let purchase_id = snapshot["purchase_id"].as_i64().unwrap();
    let purchase_v2_id = snapshot["purchase_v2_id"].as_i64().unwrap();
    // Check that both rights are live immediately before the negative control.
    // This prevents an unrelated provider failure from masquerading as revocation.
    for session in [buyer, buyer_v2] {
        assert_eq!(
            grant(correct, chapter, Some(session), Some(csrf), "{}")
                .await
                .status(),
            StatusCode::OK
        );
    }
    // A refund in the restored database must reject further signed grants.
    pg(
        url,
        &format!(
            "INSERT INTO chapter_purchase_revocations(purchase_id,reversal_reference,reason)
             VALUES({purchase_id},'ci:s334-refund-after-restore','refund'),
                   ({purchase_v2_id},'ci:s334-refund-v2-after-restore','refund')"
        ),
    );
    assert_eq!(
        grant(correct, chapter, Some(buyer), Some(csrf), "{}")
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        grant(correct, chapter, Some(buyer_v2), Some(csrf), "{}")
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    println!("DEPLOY07C_BOTH_RESTORED_REFUNDS_DENIED");
}
