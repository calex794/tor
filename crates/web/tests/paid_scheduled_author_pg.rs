//! S058: real paid book-level slot, private MinIO and author HTTP.
//! No production connections, worker activation, or schema migrations.
#![cfg(feature = "s3-paid")]

use aws_sdk_s3::{
    config::{retry::RetryConfig, BehaviorVersion, Credentials, Region},
    Client,
};
use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    Router,
};
use std::{env, num::NonZeroU32, process::Command, sync::Arc};
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, hash_password, session_token_digest},
};
use tor_books::repositories::{
    postgres::{
        book_delayed_schedule::{BookSlotFrontier, BookSlotReleaseOutcome},
        PgAuthoring,
    },
    PgCatalog,
};
use tor_books::services::PublicBookRepository;
use tor_contracts::paid_delivery::PrivateObjectDeliveryPort;
use tor_reading::repositories::{PgBookLikes, PgReader};
use tor_recommendations::repositories::PgBookStars;
use tor_social::repositories::notifications::PgNotifications;
use tor_storage::{
    repositories::{paid_delivery::PgPrivateDelivery, s3::S3PrivateStore},
    services::crypto::{ContentKek, ContentKeyring},
};
use tor_web::PgPaidAuthorPublisher;
use tower::ServiceExt;

const ENDPOINT: &str = "http://127.0.0.1:9000";
const ORIGIN: &str = "http://127.0.0.1:3098";
const BUCKET: &str = "tor-s058-scheduled-author-ci";
const SECRET: &str = "S058_UNPUBLISHED_PAID_BODY_SECRET_2026";

/// The web crate deliberately has no direct SQLx dependency. Use the same
/// restricted tor_ci psql fixture as paid_author_pg, not a second data port.
fn pg(url: &str, sql: &str) -> String {
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("/tor_ci"));
    assert_eq!(env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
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
        .expect("psql client required by isolated PG test");
    assert!(
        output.status.success(),
        "disposable fixture SQL failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

async fn request_body(app: &Router, path: &str) -> (StatusCode, String) {
    let response = app
        .clone()
        .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 2_000_000).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn post_paid(
    app: &Router,
    book: i64,
    number: i32,
    session: &str,
    csrf: &str,
    command: &str,
    delayed: bool,
) -> axum::response::Response {
    let delayed_field = if delayed {
        "&is_delayed_publication=1"
    } else {
        ""
    };
    let title = if number == 1 {
        "S058%20queued%20paid%20chapter"
    } else {
        "S058%20queued%20paid%20chapter%20two"
    };
    let form = format!(
        "number={number}&title={title}&body={SECRET}&access=paid&price_amount=175&command_key={command}&csrf_token={csrf}{delayed_field}"
    );
    app.clone()
        .oneshot(
            Request::builder()
                .uri(format!("/me/books/{book}/chapters"))
                .method("POST")
                .header(header::ORIGIN, ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(
                    header::COOKIE,
                    format!("tor-dev-session={session}; tor-dev-csrf={csrf}"),
                )
                .body(Body::from(form))
                .unwrap(),
        )
        .await
        .unwrap()
}

async fn post_release(
    app: &Router,
    book: i64,
    chapter: i64,
    session: &str,
    csrf: &str,
    revision: i64,
    version: i64,
) -> StatusCode {
    let form = format!("csrf_token={csrf}&expected_revision={revision}&version_id={version}");
    app.clone()
        .oneshot(
            Request::builder()
                .uri(format!("/me/books/{book}/chapters/{chapter}/release"))
                .method("POST")
                .header(header::ORIGIN, ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(
                    header::COOKIE,
                    format!("tor-dev-session={session}; tor-dev-csrf={csrf}"),
                )
                .body(Body::from(form))
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
}

#[tokio::test]
#[ignore = "requires disposable PG18 tor_ci and local MinIO"]
async fn s058_paid_private_browser_staging_and_exact_book_slot_release() {
    let url = env::var("TEST_DATABASE_URL").expect("disposable PostgreSQL");
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("/tor_ci"));
    assert_eq!(env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(env::var("TOR_TEST_S3_ENDPOINT").as_deref(), Ok(ENDPOINT));

    let config = aws_sdk_s3::Config::builder()
        .behavior_version(BehaviorVersion::latest())
        .region(Region::new("us-east-1"))
        .credentials_provider(Credentials::new(
            env::var("TOR_TEST_S3_ACCESS_KEY").unwrap(),
            env::var("TOR_TEST_S3_SECRET_KEY").unwrap(),
            None,
            None,
            "s058-paid-scheduled",
        ))
        .endpoint_url(ENDPOINT)
        .force_path_style(true)
        .retry_config(RetryConfig::standard().with_max_attempts(1))
        .build();
    let client = Client::from_conf(config);
    client.create_bucket().bucket(BUCKET).send().await.unwrap();
    let store = S3PrivateStore::new(client, BUCKET.to_owned()).unwrap();

    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool();
    let accounts = PgAccounts::from_pool(pool.clone());
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let owner_session = generate_session_token();
    let pass = hash_password("S058PaidAuthorCI_2026_LongPassword").unwrap();
    let owner = accounts
        .register_with_session(
            &format!("s058-paid-scheduled-{nonce}@example.invalid"),
            "S058 paid author",
            &pass,
            &session_token_digest(&owner_session),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let subscriber_session = generate_session_token();
    let subscriber = accounts
        .register_with_session(
            &format!("s058-paid-follower-{nonce}@example.invalid"),
            "S058 paid follower",
            &pass,
            &session_token_digest(&subscriber_session),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let book: i64 = pg(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level,
                               visibility_status,registration_requires_review)
             VALUES('ci:s058-paid-author:{nonce}','ru','S058 scheduled paid book {nonce}','draft',{owner},'basic',
                    'pending_moderation',true)
             RETURNING id"
        ),
    )
    .parse()
    .unwrap();

    let author = PgAuthoring::new(pool.clone());
    author
        .replace_book_delayed_schedule(owner, book, false, 1, &["09:00".to_owned()])
        .await
        .unwrap();
    let keyring = Arc::new(
        ContentKeyring::with_v2(
            Arc::new(ContentKek::from_bytes([0x41; 32])),
            Arc::new(ContentKek::from_bytes([0x42; 32])),
        )
        .unwrap()
        .with_active_id("content-kek-v2")
        .unwrap(),
    );
    let signer: Arc<dyn PrivateObjectDeliveryPort> = Arc::new(
        PgPrivateDelivery::with_keyring(
            pool.clone(),
            store.clone(),
            keyring.clone(),
            BUCKET.to_owned(),
        )
        .unwrap(),
    );
    let publisher = PgPaidAuthorPublisher::new(catalog.clone(), store, keyring, BUCKET.to_owned())
        .unwrap()
        .with_bodyless_http();
    let app = tor_web::router_with_postgres_reading_auth_paid_grants_browser_author(
        catalog,
        PgReader::new(pool.clone()),
        accounts,
        (false, ORIGIN.to_owned()),
        (signer, ENDPOINT.to_owned()),
        None,
        publisher,
    )
    .unwrap();
    let csrf = generate_session_token();
    let command = generate_session_token();

    let form = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/me/books/{book}/chapters/new"))
                .header(header::COOKIE, format!("tor-dev-session={owner_session}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(form.status(), StatusCode::OK);
    let form_body = to_bytes(form.into_body(), 2_000_000).await.unwrap();
    let form_html = String::from_utf8_lossy(&form_body);
    assert!(form_html.contains("type=\"checkbox\" name=\"access\" value=\"paid\""));
    assert!(form_html.contains("name=\"is_delayed_publication\""));
    assert!(!form_html.contains("chapter-paid-unavailable"));
    assert!(!form_html.contains("/chapters/illustrated"));

    assert_eq!(
        post_paid(&app, book, 1, &owner_session, &csrf, &command, true)
            .await
            .status(),
        StatusCode::SEE_OTHER,
        "author must be able to privately stage a paid book-scheduled chapter"
    );
    assert_eq!(
        post_paid(&app, book, 1, &owner_session, &csrf, &command, true)
            .await
            .status(),
        StatusCode::SEE_OTHER,
        "retrying delayed save may not create another edition"
    );

    let staged = pg(
        &url,
        &format!(
            "SELECT c.id || '|' || v.id || '|' || c.visibility || '|' ||
                    c.access_level || '|' || c.price_amount || '|' || o.state
             FROM chapters c JOIN chapter_versions v ON v.chapter_id=c.id
             JOIN storage_objects o ON o.id=v.storage_object_id
             JOIN chapter_reader_manifests m ON m.chapter_id=c.id
               AND m.version_id=v.id AND m.storage_object_id=o.id
             WHERE c.book_id={book}"
        ),
    );
    let columns = staged.split('|').collect::<Vec<_>>();
    assert_eq!(columns.len(), 6);
    let chapter: i64 = columns[0].parse().unwrap();
    let version: i64 = columns[1].parse().unwrap();
    assert_eq!((&columns[2..]), &["draft", "paid", "175", "attached"]);
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(body_markdown) FROM chapter_versions WHERE chapter_id={chapter}"
            ),
        ),
        "0",
        "the scheduled paid author path must keep staged Markdown out of PG"
    );
    let count_before: i64 = pg(
        &url,
        &format!("SELECT count(*) FROM chapter_publications WHERE chapter_id={chapter}"),
    )
    .parse()
    .unwrap();
    assert_eq!(
        count_before, 0,
        "private ciphertext is not reader publication"
    );
    // Before approval, a verified private edition has no reader route or fact.
    let (closed_status, _) = request_body(&app, &format!("/books/{book}")).await;
    assert_eq!(closed_status, StatusCode::NOT_FOUND);
    let (closed_status, closed_body) = request_body(&app, &format!("/reader/{chapter}")).await;
    assert_eq!(closed_status, StatusCode::NOT_FOUND);
    assert!(!closed_body.contains(SECRET));
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM chapter_first_release_events WHERE chapter_id={chapter}"
            ),
        ),
        "0",
    );
    // Independent reviewer fixture, using the same immutable registration
    // decision and visibility revision contract as the moderation service.
    assert_eq!(
        pg(
            &url,
            &format!(
                "WITH approved AS (
                     INSERT INTO book_registration_decisions
                         (book_id,reviewer_user_id,outcome,expected_visibility_revision,resulting_visibility_revision)
                     SELECT id,{subscriber},'approved',visibility_status_revision,visibility_status_revision+1
                     FROM books WHERE id={book} AND visibility_status='pending_moderation'
                     RETURNING id,book_id,resulting_visibility_revision
                 )
                 UPDATE books b SET visibility_status='active',
                     visibility_status_revision=approved.resulting_visibility_revision,
                     registration_approval_decision_id=approved.id
                 FROM approved WHERE b.id=approved.book_id RETURNING b.visibility"
            ),
        ),
        "public",
    );
    assert_eq!(
        pg(
            &url,
            &format!(
                "INSERT INTO reader_book_follows(user_id,book_id)
                 VALUES({subscriber},{book}) RETURNING user_id"
            ),
        ),
        subscriber.to_string(),
    );
    assert_eq!(
        post_paid(&app, book, 1, &owner_session, &csrf, &command, false)
            .await
            .status(),
        StatusCode::CONFLICT,
        "the delayed command key cannot change into immediate publication"
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT count(*) FROM chapter_publications WHERE chapter_id={chapter}"),
        ),
        "0",
        "approval must not release a delayed paid chapter",
    );
    // Diagnose the live book-page gate independently from the scheduled
    // chapter release. A public book with no released chapters must be 200.
    let book_row = pg(
        &url,
        &format!(
            "SELECT visibility || '|' || visibility_status || '|' || access_level ||
                    '|' || admin_hold::text || '|' || is_deleted::text
             FROM books WHERE id={book}"
        ),
    );
    assert_eq!(book_row, "public|active|basic|false|false");
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM books WHERE id={book}
                   AND visibility='public' AND NOT admin_hold AND NOT is_deleted"
            )
        ),
        "1",
        "the exact public predicate must include the new book in psql"
    );
    let catalog_probe = PgCatalog::new(pool.clone());
    assert!(
        catalog_probe
            .get_public(book as u64)
            .await
            .unwrap()
            .is_some(),
        "Catalog SQLx must see the same book as psql"
    );
    let fresh_reader = PgReader::connect(&url).await.unwrap();
    assert!(
        fresh_reader
            .public_book_page(book as u64, 100, None)
            .await
            .unwrap()
            .is_some(),
        "fresh Reader SQLx pool must see the same book as psql"
    );
    drop(fresh_reader);
    let public_reader = PgReader::new(pool.clone());
    let public_book = public_reader
        .public_book_page(book as u64, 100, None)
        .await
        .unwrap()
        .expect("reader must expose public parent before chapter release");
    assert!(public_book.chapters.is_empty());
    // Every additional public-book HTTP gate must independently accept
    // the same new public book. This rules out unrelated rating/likes 404s.
    assert!(
        PgBookStars::new(pool.clone())
            .visible_summary(book)
            .await
            .unwrap()
            .is_some(),
        "public book star projection must exist even before first chapter"
    );
    assert!(
        PgBookLikes::new(pool.clone())
            .public_count(book)
            .await
            .unwrap()
            .is_some(),
        "public book likes projection must exist even before first chapter"
    );
    // Compare the same public book through the plain reader router. If this
    // responds 200 but the paid-author router responds 404, the bug belongs
    // to the extra auth/middleware composition, not scheduling or SQL.
    let simple = tor_web::router_with_postgres_reading(
        PgCatalog::connect(&url).await.unwrap(),
        PgReader::new(pool.clone()),
    );
    let (simple_status, _) = request_body(&simple, &format!("/books/{book}")).await;
    assert_eq!(
        simple_status,
        StatusCode::OK,
        "plain public reader router must show the scheduled book"
    );
    let (toc_before_status, toc_before) =
        request_body(&app, &format!("/api/v1/books/{book}/toc")).await;
    assert_eq!(toc_before_status, StatusCode::OK);
    let (before_status, before) = request_body(&app, &format!("/books/{book}")).await;
    assert_eq!(
        before_status,
        StatusCode::OK,
        "book page must load before release; public JSON TOC is {toc_before_status}, book row is {book_row}"
    );
    assert!(
        !toc_before.contains("S058 queued paid chapter"),
        "draft must not appear in public JSON TOC"
    );
    let (locked_status, locked) = request_body(&app, &format!("/reader/{chapter}")).await;
    assert_eq!(
        locked_status,
        StatusCode::NOT_FOUND,
        "unreleased paid edition must not expose a reader or paywall"
    );
    assert!(!locked.contains(SECRET));
    assert!(
        !before.contains(SECRET),
        "plaintext must never be in book HTML"
    );
    assert!(
        !before.contains("S058 queued paid chapter"),
        "draft TOC must not expose chapter title"
    );

    // Enabling automation after staging must pick the same private edition.
    let settings = author.get_book_delayed_schedule(owner, book).await.unwrap();
    assert!(!settings.enabled);
    author
        .replace_book_delayed_schedule(owner, book, true, 1, &["09:00".to_owned()])
        .await
        .unwrap();
    // Make the specific book's next slot due. No worker is activated.
    assert_eq!(
        pg(
            &url,
            &format!(
                "UPDATE book_delayed_publication_settings
                 SET next_slot_at=clock_timestamp()-interval '1 second'
                 WHERE book_id={book} RETURNING book_id"
            ),
        ),
        book.to_string(),
    );
    let token = generate_session_token();
    let claim = author.claim_due_book_slot(&token).await.unwrap().unwrap();
    assert_eq!(
        author.bind_book_slot_frontier(&claim, &token).await,
        Ok(BookSlotFrontier::Ready(chapter))
    );
    let still_private: i64 = pg(
        &url,
        &format!("SELECT count(*) FROM chapter_publications WHERE chapter_id={chapter}"),
    )
    .parse()
    .unwrap();
    assert_eq!(still_private, 0);
    assert_eq!(
        author.release_bound_book_slot(&claim, &token).await,
        Ok(BookSlotReleaseOutcome::Released {
            chapter_id: chapter,
            version_id: version
        })
    );
    assert!(author
        .release_bound_book_slot(&claim, &token)
        .await
        .is_err());
    let published = pg(
        &url,
        &format!(
            "SELECT c.visibility || '|' || c.access_level || '|' ||
                    c.price_amount || '|' || p.version_id
             FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id
             WHERE c.id={chapter}"
        ),
    );
    assert_eq!(published, format!("public|paid|175|{version}"));
    let counts = pg(
        &url,
        &format!(
            "SELECT
             (SELECT count(*) FROM chapter_first_release_events WHERE chapter_id={chapter})
             || '|' ||
             (SELECT count(*) FROM chapter_encrypted_release_events WHERE chapter_id={chapter})
             || '|' ||
             (SELECT count(*) FROM outbox_events
              WHERE dedupe_key='chapter-published:{chapter}:{version}')"
        ),
    );
    assert_eq!(counts, "1|1|1");
    let notifications = PgNotifications::new(pool.clone());
    notifications.fanout_chapter_releases(4).await.unwrap();
    notifications.deliver_pending(4).await.unwrap();
    notifications.fanout_chapter_releases(4).await.unwrap();
    notifications.deliver_pending(4).await.unwrap();
    let alert = pg(
        &url,
        &format!(
            "SELECT COUNT(*)::text || '|' || MIN(kind) || '|' || MIN(url)
             FROM user_notifications
             WHERE recipient_user_id={subscriber}
               AND kind='chapter_created'"
        ),
    );
    assert_eq!(alert, format!("1|chapter_created|/reader/{chapter}"));
    let event_state = pg(
        &url,
        &format!(
            "SELECT COUNT(*) FROM outbox_events
             WHERE event_type IN ('ChapterPublished','reader.chapter.released')
               AND aggregate_id={chapter} AND delivered_at IS NOT NULL"
        ),
    );
    assert_eq!(
        event_state, "2",
        "root and recipient event are acknowledged"
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT title FROM chapters WHERE id={chapter}")
        ),
        "S058 queued paid chapter",
        "author-supplied title must be stored unchanged"
    );
    let (toc_after_status, toc_after) =
        request_body(&app, &format!("/api/v1/books/{book}/toc")).await;
    assert_eq!(toc_after_status, StatusCode::OK);
    assert!(
        toc_after.contains("S058 queued paid chapter"),
        "scheduled paid release must enter the public JSON TOC"
    );
    let (after_status, after) = request_body(&app, &format!("/books/{book}")).await;
    assert_eq!(
        after_status,
        StatusCode::OK,
        "book page must load after release"
    );
    assert!(
        after.contains("S058 queued paid chapter"),
        "scheduled paid release must enter the rendered book TOC"
    );
    let (paywall_status, paywall) = request_body(&app, &format!("/reader/{chapter}")).await;
    assert_eq!(
        paywall_status,
        StatusCode::OK,
        "released paid chapter is advertised by paywall, never free plaintext"
    );
    assert!(
        paywall.contains("Платная глава"),
        "anonymous reader must encounter the existing paid paywall"
    );
    assert!(!paywall.contains(SECRET));
    assert!(
        !after.contains(SECRET),
        "published paid HTML must not reveal plaintext"
    );
    // Ordinary paid Save on a registration draft is not delayed publication.
    let ordinary_book: i64 = pg(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level,
                               visibility_status,registration_requires_review)
             VALUES('ci:book-unify-paid:{nonce}','ru','Ordinary paid {nonce}','draft',{owner},'basic',
                    'pending_moderation',true) RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let ordinary_form = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/me/books/{ordinary_book}/chapters/new"))
                .header(header::COOKIE, format!("tor-dev-session={owner_session}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ordinary_form.status(), StatusCode::OK);
    let ordinary_form_body = to_bytes(ordinary_form.into_body(), 2_000_000)
        .await
        .unwrap();
    let ordinary_html = String::from_utf8_lossy(&ordinary_form_body);
    assert!(ordinary_html.contains(r#"type="checkbox" name="access" value="paid""#));
    assert!(!ordinary_html.contains("chapter-paid-unavailable"));
    let ordinary_key = generate_session_token();
    for _ in 0..2 {
        let response = post_paid(
            &app,
            ordinary_book,
            1,
            &owner_session,
            &csrf,
            &ordinary_key,
            false,
        )
        .await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            response.headers()[header::LOCATION].to_str().unwrap(),
            format!("/me/books/{ordinary_book}")
        );
    }
    let ordinary: i64 = pg(
        &url,
        &format!(
            "SELECT c.id FROM chapters c JOIN chapter_versions v ON v.chapter_id=c.id
             JOIN storage_objects o ON o.id=v.storage_object_id
             WHERE c.book_id={ordinary_book} AND c.visibility='draft'
               AND c.author_registration_release_pending AND v.body_markdown IS NULL
               AND o.state='attached' AND o.verified_at IS NOT NULL
               AND NOT EXISTS (SELECT 1 FROM chapter_publications p WHERE p.chapter_id=c.id)
               AND NOT EXISTS (SELECT 1 FROM chapter_first_release_events f WHERE f.chapter_id=c.id)"
        ),
    )
    .parse()
    .unwrap();
    let (status, html) = request_body(&app, &format!("/reader/{ordinary}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(!html.contains(SECRET));
    assert_eq!(
        pg(
            &url,
            &format!(
                "WITH approved AS (
                     INSERT INTO book_registration_decisions
                         (book_id,reviewer_user_id,outcome,expected_visibility_revision,resulting_visibility_revision)
                     SELECT id,{subscriber},'approved',visibility_status_revision,visibility_status_revision+1
                     FROM books WHERE id={ordinary_book} AND visibility_status='pending_moderation'
                     RETURNING id,book_id,resulting_visibility_revision
                 )
                 UPDATE books b SET visibility_status='active',
                     visibility_status_revision=approved.resulting_visibility_revision,
                     registration_approval_decision_id=approved.id
                 FROM approved WHERE b.id=approved.book_id RETURNING b.visibility"
            ),
        ),
        "public",
    );
    let proof = pg(
        &url,
        &format!(
            "SELECT c.visibility || '|' || c.price_amount || '|' ||
                    c.author_registration_release_pending::text || '|' ||
                    (SELECT count(*) FROM chapter_first_release_events f WHERE f.chapter_id=c.id) || '|' ||
                    (SELECT count(*) FROM chapter_encrypted_release_events e WHERE e.chapter_id=c.id) || '|' ||
                    (SELECT count(*) FROM outbox_events e WHERE e.dedupe_key=
                        'chapter-published:' || c.id || ':' || p.version_id)
             FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id WHERE c.id={ordinary}"
        ),
    );
    assert_eq!(proof, "public|175|false|1|1|1");
    assert!(author
        .owned_queue_head(owner, ordinary_book)
        .await
        .unwrap()
        .is_none());
    let (status, html) = request_body(&app, &format!("/reader/{ordinary}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Платная глава"));
    assert!(!html.contains(SECRET));

    // The automatic witness above enables the timer after staging. Repeat
    // through the real HTTP entry point on a separate book while disabled.
    let manual_book: i64 = pg(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:s058-paid-manual:{nonce}','ru','S058 manual paid book {nonce}','public',{owner},'basic')
             RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let disabled = author
        .replace_book_delayed_schedule(owner, manual_book, false, 1, &["09:00".to_owned()])
        .await
        .unwrap();
    assert!(!disabled.enabled);
    for number in [1, 2] {
        assert_eq!(
            post_paid(
                &app,
                manual_book,
                number,
                &owner_session,
                &csrf,
                &generate_session_token(),
                true,
            )
            .await
            .status(),
            StatusCode::SEE_OTHER
        );
    }
    let pending = pg(
        &url,
        &format!(
            "SELECT c.id || '|' || v.id || '|' || c.edit_revision
             FROM chapters c JOIN chapter_versions v ON v.chapter_id=c.id
             JOIN storage_objects o ON o.id=v.storage_object_id
             WHERE c.book_id={manual_book} AND c.visibility='draft'
               AND c.access_level='paid' AND o.state='attached'
               AND o.verified_at IS NOT NULL AND v.body_markdown IS NULL
             ORDER BY c.chapter_no"
        ),
    );
    let rows: Vec<Vec<i64>> = pending
        .lines()
        .map(|line| {
            line.split('|')
                .map(|value| value.parse().unwrap())
                .collect()
        })
        .collect();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row.len() == 3));
    let (first_id, first_version, first_rev) = (rows[0][0], rows[0][1], rows[0][2]);
    let (next_id, next_version, next_rev) = (rows[1][0], rows[1][1], rows[1][2]);
    let first = author
        .owned_queue_head(owner, manual_book)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (first.chapter_id, first.version_id),
        (first_id, Some(first_version))
    );
    assert!(first.paid);
    let public = PgReader::new(pool.clone())
        .public_book_page(manual_book as u64, 100, None)
        .await
        .unwrap()
        .unwrap();
    assert!(public.chapters.is_empty());
    for id in [first_id, next_id] {
        let (status, html) = request_body(&app, &format!("/reader/{id}")).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(!html.contains(SECRET));
    }
    let occurrences_before = pg(
        &url,
        &format!(
            "SELECT count(*) FROM book_delayed_publication_occurrences WHERE book_id={manual_book}"
        ),
    );
    assert_eq!(occurrences_before, "0");
    assert_eq!(
        post_release(
            &app,
            manual_book,
            next_id,
            &owner_session,
            &csrf,
            next_rev,
            next_version,
        )
        .await,
        StatusCode::CONFLICT
    );
    assert_eq!(
        post_release(
            &app,
            manual_book,
            first_id,
            &owner_session,
            &csrf,
            first_rev,
            next_version,
        )
        .await,
        StatusCode::CONFLICT
    );
    assert!(matches!(
        post_release(
            &app,
            manual_book,
            first_id,
            &subscriber_session,
            &csrf,
            first_rev,
            first_version,
        )
        .await,
        StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
    ));
    assert_eq!(
        pg(
            &url,
            &format!("SELECT count(*) FROM chapter_publications p JOIN chapters c ON c.id=p.chapter_id WHERE c.book_id={manual_book}"),
        ),
        "0"
    );
    assert_eq!(
        post_release(
            &app,
            manual_book,
            first_id,
            &owner_session,
            &csrf,
            first_rev,
            first_version,
        )
        .await,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        post_release(
            &app,
            manual_book,
            first_id,
            &owner_session,
            &csrf,
            first_rev,
            first_version,
        )
        .await,
        StatusCode::CONFLICT
    );
    assert_eq!(
        author
            .get_book_delayed_schedule(owner, manual_book)
            .await
            .unwrap(),
        disabled,
        "manual release must not enable or advance the timer"
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT count(*) FROM book_delayed_publication_occurrences WHERE book_id={manual_book}"),
        ),
        occurrences_before
    );
    let next = author
        .owned_queue_head(owner, manual_book)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (next.chapter_id, next.version_id),
        (next_id, Some(next_version))
    );
    let proof = pg(
        &url,
        &format!(
            "SELECT c.visibility || '|' || c.access_level || '|' ||
                    c.price_amount || '|' || p.version_id || '|' ||
                    (SELECT count(*) FROM chapter_first_release_events WHERE chapter_id={first_id}) || '|' ||
                    (SELECT count(*) FROM chapter_encrypted_release_events WHERE chapter_id={first_id}) || '|' ||
                    (SELECT count(*) FROM outbox_events WHERE dedupe_key='chapter-published:{first_id}:{first_version}') || '|' ||
                    (SELECT count(*) FROM chapter_publications WHERE chapter_id={next_id})
             FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id
             WHERE c.id={first_id}"
        ),
    );
    assert_eq!(proof, format!("public|paid|175|{first_version}|1|1|1|0"));
    let (status, html) = request_body(&app, &format!("/reader/{first_id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Платная глава"));
    assert!(!html.contains(SECRET));
    let (status, html) = request_body(&app, &format!("/reader/{next_id}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(!html.contains(SECRET));
    let (status, toc) = request_body(&app, &format!("/api/v1/books/{manual_book}/toc")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(toc.contains("S058 queued paid chapter"));
    assert!(!toc.contains("S058 queued paid chapter two"));
    assert!(!toc.contains(SECRET));
    eprintln!("S058_MANUAL_PAID_TIMER_OFF_OK: exact paid edition, unchanged timer, denied replay");
    pool.close().await;
}
