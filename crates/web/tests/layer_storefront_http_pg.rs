//! D-05/S031: real NEwBOO browser path against disposable PostgreSQL.
use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    response::Response,
    Router,
};
use std::{num::NonZeroU32, process::Command};
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, hash_password, session_token_digest},
};
use tor_books::repositories::PgCatalog;
use tor_commerce::repositories::layers::PgLayers;
use tor_contracts::paid_delivery::PositiveId;
use tor_reading::repositories::PgReader;
use tower::ServiceExt;

#[path = "support/isolated_env.rs"]
mod isolated_env;

const ORIGIN: &str = "http://127.0.0.1:3098";

fn pg(url: &str, sql: &str) -> i64 {
    assert!(
        url.starts_with("postgresql://tor_app:") && url.ends_with("/tor_ci"),
        "financial HTTP test requires disposable tor_ci"
    );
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
        .expect("psql");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

async fn user(accounts: &PgAccounts, role: &str) -> (i64, String) {
    let token = generate_session_token();
    let email = format!(
        "d05-storefront-{role}-{}@example.test",
        token[..12].to_ascii_lowercase()
    );
    let actor = accounts
        .register_with_session(
            &email,
            "Читатель",
            &hash_password("D05NewbooStorefrontVeryStrongPassword2026").unwrap(),
            &session_token_digest(&token),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    (actor, token)
}

async fn get(app: &Router, uri: &str, session: Option<&str>) -> Response {
    let mut req = Request::builder().method("GET").uri(uri);
    if let Some(session) = session {
        req = req.header(header::COOKIE, format!("tor-dev-session={session}"));
    }
    app.clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

async fn form(
    app: &Router,
    uri: &str,
    fields: &str,
    token: &str,
    csrf: &str,
    origin: Option<&str>,
) -> Response {
    let mut req = Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(
            header::COOKIE,
            format!("tor-dev-session={token}; tor-dev-csrf={csrf}"),
        );
    if let Some(origin) = origin {
        req = req.header(header::ORIGIN, origin);
    }
    app.clone()
        .oneshot(req.body(Body::from(fields.to_owned())).unwrap())
        .await
        .unwrap()
}

async fn html(reply: Response) -> String {
    String::from_utf8(
        to_bytes(reply.into_body(), 128 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap()
}

fn input(html: &str, field: &str) -> String {
    let marker = format!("name=\"{field}\" value=\"");
    html.split(&marker)
        .nth(1)
        .expect("server generated hidden purchase field")
        .split('"')
        .next()
        .unwrap()
        .to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable tor_ci and explicitly enabled Layer storefront"]
async fn d_05_newboo_layer_offer_form_ledger_and_private_library() {
    for name in ["TOR_LAYER_CHECKOUT_ENABLED", "TOR_PAID_CHECKOUT_ENABLED"] {
        assert_eq!(
            std::env::var(name).as_deref(),
            Ok("1"),
            "{name} must be explicitly enabled"
        );
    }
    if !isolated_env::configured_child_ready(
        "d_05_newboo_layer_offer_form_ledger_and_private_library",
        &[
            ("TOR_LAYER_CHECKOUT_ENABLED", "1"),
            ("TOR_PAID_CHECKOUT_ENABLED", "1"),
        ],
        &["TOR_LAYER_PAGES_ENABLED"],
    ) {
        return;
    }
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("/tor_ci"));
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool().clone();
    let reader = PgReader::new(pool.clone());
    let accounts = PgAccounts::from_pool(pool.clone());
    let (author, _) = user(&accounts, "owner").await;
    let (buyer, buyer_token) = user(&accounts, "buyer").await;
    let (_, stranger_token) = user(&accounts, "stranger").await;
    pg(
        &url,
        &format!(
            "INSERT INTO reader_wallet_accounts(user_id,balance_minor,currency)
                 VALUES({buyer},450,'RUB') RETURNING balance_minor"
        ),
    );
    let book = pg(
        &url,
        &format!("INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
                 VALUES('ci:d05:storefront:{author}','ru','Книга <script>alert(1)</script>','public',{author},'basic')
                 RETURNING id"),
    );
    let chapter = pg(
        &url,
        &format!(
            "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
             VALUES({book},1,'Глава для подписчика','public','paid',75) RETURNING id"
        ),
    );
    let published = pg(
        &url,
        &format!(
            "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
             VALUES({chapter},1,'SECRET-LAYER-CHAPTER-PLAIN-TEXT') RETURNING id"
        ),
    );
    pg(
        &url,
        &format!(
            "INSERT INTO chapter_publications(chapter_id,version_id)
             VALUES({chapter},{published}) RETURNING chapter_id"
        ),
    );
    let hidden = pg(
        &url,
        &format!("INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id)
                 VALUES('ci:d05:storefront:hidden:{author}','ru','SECRET-DRAFT-LAYER','draft',{author})
                 RETURNING id"),
    );
    let layers = PgLayers::new(pool.clone());
    let layer = layers
        .create_layer(PositiveId::new(author).unwrap(), "Пакет <b>автора</b>")
        .await
        .unwrap();
    let first_version = layers
        .add_book(
            PositiveId::new(author).unwrap(),
            PositiveId::new(layer).unwrap(),
            PositiveId::new(book).unwrap(),
        )
        .await
        .unwrap();
    let current = layers
        .add_book(
            PositiveId::new(author).unwrap(),
            PositiveId::new(layer).unwrap(),
            PositiveId::new(hidden).unwrap(),
        )
        .await
        .unwrap();
    assert_ne!(current, first_version);
    let offer = layers
        .publish_offer(
            PositiveId::new(author).unwrap(),
            PositiveId::new(layer).unwrap(),
            125,
            false,
        )
        .await
        .unwrap();
    let path = format!("/layers/{layer}");
    // Public offers and owned terms do not require financial activation.
    // Run both stop modes on this same offer and wallet before enabling checkout.
    let fixture = serde_json::json!({
        "layer": layer,
        "buyer": buyer,
        "buyer_token": buyer_token,
        "offer": offer,
        "current": current,
    })
    .to_string();
    tokio::task::spawn_blocking(move || {
        let flags = [
            ("TOR_TEST_LAYER_FIXTURE", fixture.as_str()),
            ("TOR_LAYER_CHECKOUT_ENABLED", "0"),
            ("TOR_PAID_CHECKOUT_ENABLED", "0"),
        ];
        isolated_env::run_child(
            "layer_checkout_stopped_child",
            &flags,
            &["TOR_LAYER_PAGES_ENABLED"],
        );
        let mut flags = flags.to_vec();
        flags.push(("TOR_LAYER_PAGES_ENABLED", "0"));
        isolated_env::run_child("layer_checkout_stopped_child", &flags, &[]);
    })
    .await
    .expect("both Layer stop modes must execute");
    assert_eq!(
        pg(
            &url,
            &format!("SELECT balance_minor FROM reader_wallet_accounts WHERE user_id={buyer}")
        ),
        450
    );
    let app = tor_web::router_with_postgres_reading_auth(
        catalog,
        reader,
        accounts,
        false,
        ORIGIN.to_owned(),
    );
    let public = get(&app, &path, None).await;
    assert_eq!(public.status(), StatusCode::OK);
    assert_eq!(public.headers()[header::CACHE_CONTROL], "no-store");
    let public = html(public).await;
    assert!(public.contains("layers-public-layout"));
    assert!(public.contains("tor-package-hero"));
    assert!(public.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(public.contains("Пакет &lt;b&gt;автора&lt;/b&gt;"));
    assert!(!public.contains("SECRET-DRAFT-LAYER"));
    assert!(!public.contains("layer-purchase-form"));
    assert!(public.contains("Войти и подписаться"));

    let profile_name = format!("D05Creator{author}");
    pg(
        &url,
        &format!("UPDATE users SET display_name='{profile_name}' WHERE id={author} RETURNING id"),
    );
    let profile = get(&app, &format!("/users/{profile_name}"), None).await;
    assert_eq!(profile.status(), StatusCode::OK);
    let profile = html(profile).await;
    assert!(profile.contains("profile-packages"));
    assert!(profile.contains(&format!(r#"href="{path}""#)));
    assert!(profile.contains("Пакет &lt;b&gt;автора&lt;/b&gt;"));
    assert!(profile.contains("data-profile-package="));
    assert!(profile.contains("1,25 PC"));
    assert!(profile.contains("Книг без пометки: 1"));
    assert!(!profile.contains("Оценка пакета"));
    assert!(!profile.contains("SECRET-DRAFT-LAYER"));
    assert!(!profile.contains("SECRET-LAYER-CHAPTER-PLAIN-TEXT"));

    let buyer_page = get(&app, &path, Some(&buyer_token)).await;
    assert_eq!(buyer_page.status(), StatusCode::OK);
    let csrf_cookie = buyer_page
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .find_map(|v| {
            let s = v.to_str().ok()?;
            s.strip_prefix("tor-dev-csrf=")
                .map(|x| x.split(';').next().unwrap().to_owned())
        })
        .expect("CSRF cookie");
    let page = html(buyer_page).await;
    let csrf = input(&page, "csrf_token");
    assert_eq!(csrf, csrf_cookie);
    let key = input(&page, "idempotency_key");
    assert_eq!(key.len(), 43);
    // Feedback forms are independent from checkout. No purchase is needed
    // and the rating is the package's own value, not a book rating.
    assert!(public.contains("Оценок пока нет"));
    assert!(!public.contains("aria-label=\"Оценить пакет\""));
    assert!(page.contains("aria-label=\"Оценить пакет\""));
    let feedback_path = format!("{path}/feedback");
    let rate = format!("csrf_token={csrf}&action=rate&score=4");
    assert_eq!(
        form(&app, &feedback_path, &rate, &buyer_token, &csrf, None)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        form(
            &app,
            &feedback_path,
            &rate,
            &buyer_token,
            &csrf,
            Some(ORIGIN)
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    let rated = html(get(&app, &path, None).await).await;
    assert!(rated.contains("Оценка пакета 4.00 из 5"));
    let rated_profile = html(get(&app, &format!("/users/{profile_name}"), None).await).await;
    assert!(rated_profile.contains("Оценка пакета 4.00 из 5"));
    assert!(rated_profile.contains("Оценок: 1"));
    let comment_key = input(&page, "request_key");
    let comment = format!(
        "csrf_token={csrf}&action=comment&request_key={comment_key}&body=%3Cscript%3Ed2%3C%2Fscript%3E"
    );
    let reply = form(
        &app,
        &feedback_path,
        &comment,
        &buyer_token,
        &csrf,
        Some(ORIGIN),
    )
    .await;
    assert_eq!(reply.status(), StatusCode::SEE_OTHER);
    let guest = html(get(&app, &path, None).await).await;
    assert!(guest.contains("&lt;script&gt;d2&lt;/script&gt;"));
    assert!(!guest.contains("<script>d2</script>"));
    assert!(!guest.contains("Удалить комментарий"));
    let buyer_feedback = html(get(&app, &path, Some(&buyer_token)).await).await;
    let comment_id = input(&buyer_feedback, "comment_id");
    let remove = format!("csrf_token={csrf}&action=delete&comment_id={comment_id}");
    assert_eq!(
        form(
            &app,
            &feedback_path,
            &remove,
            &stranger_token,
            &csrf,
            Some(ORIGIN),
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        form(
            &app,
            &feedback_path,
            &remove,
            &buyer_token,
            &csrf,
            Some(ORIGIN),
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    let deleted = html(get(&app, &path, None).await).await;
    assert!(!deleted.contains("&lt;script&gt;d2&lt;/script&gt;"));
    let form_body = format!(
        "csrf_token={csrf}&idempotency_key={key}&expected_offer_id={offer}&expected_version_id={current}&expected_price_minor=125&confirm=1"
    );
    assert_eq!(
        form(
            &app,
            &format!("{path}/purchase"),
            &form_body,
            &buyer_token,
            &csrf,
            None
        )
        .await
        .status(),
        StatusCode::FORBIDDEN,
    );
    let without_consent = form_body.replace("&confirm=1", "");
    assert_eq!(
        form(
            &app,
            &format!("{path}/purchase"),
            &without_consent,
            &buyer_token,
            &csrf,
            Some(ORIGIN)
        )
        .await
        .status(),
        StatusCode::UNPROCESSABLE_ENTITY,
    );
    assert_eq!(
        form(
            &app,
            &format!("{path}/purchase"),
            &form_body,
            &stranger_token,
            &csrf,
            Some(ORIGIN)
        )
        .await
        .status(),
        StatusCode::CONFLICT,
        "another session cannot charge the intended buyer's wallet",
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT balance_minor FROM reader_wallet_accounts WHERE user_id={buyer}")
        ),
        450
    );

    let purchased = form(
        &app,
        &format!("{path}/purchase"),
        &form_body,
        &buyer_token,
        &csrf,
        Some(ORIGIN),
    )
    .await;
    assert_eq!(purchased.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        purchased.headers()[header::LOCATION],
        format!("{path}?purchased=1")
    );
    assert_eq!(purchased.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        pg(
            &url,
            &format!("SELECT balance_minor FROM reader_wallet_accounts WHERE user_id={buyer}")
        ),
        325
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT COUNT(*) FROM commerce_layer_terms WHERE user_id={buyer}")
        ),
        1
    );

    assert_eq!(
        form(
            &app,
            &format!("{path}/purchase"),
            &form_body,
            &buyer_token,
            &csrf,
            Some(ORIGIN)
        )
        .await
        .status(),
        StatusCode::SEE_OTHER,
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT balance_minor FROM reader_wallet_accounts WHERE user_id={buyer}")
        ),
        325
    );
    assert_eq!(pg(&url, &format!("SELECT COUNT(*) FROM reader_wallet_entries WHERE user_id={buyer} AND kind='layer_purchase'")), 1);

    let scoped_terms = tor_commerce::repositories::layer_storefront::purchased_terms(buyer, &pool)
        .await
        .unwrap();
    assert_eq!(scoped_terms.len(), 1);
    assert_eq!(scoped_terms[0].first_readable_chapter, Some(chapter));
    assert!(scoped_terms[0].state == "active");
    assert_eq!(
        tor_commerce::repositories::layer_storefront::purchased_terms(buyer + 10000, &pool)
            .await
            .unwrap()
            .len(),
        0,
        "terms are user scoped"
    );
    let terms = get(&app, "/me/library/layers", Some(&buyer_token)).await;
    assert_eq!(terms.status(), StatusCode::OK);
    let terms = html(terms).await;
    assert!(terms.contains("Пакет &lt;b&gt;автора&lt;/b&gt;"));
    assert!(terms.contains("Доступен"));
    let historical_buyer = buyer_token.clone();
    let historical_chapter = chapter.to_string();
    tokio::task::spawn_blocking(move || {
        isolated_env::run_child(
            "layer_historical_read_only_child",
            &[
                ("TOR_LAYER_CHECKOUT_ENABLED", "0"),
                ("TOR_PAID_CHECKOUT_ENABLED", "0"),
                ("TOR_TEST_LAYER_BUYER", &historical_buyer),
                ("TOR_TEST_LAYER_CHAPTER", &historical_chapter),
            ],
            &["TOR_LAYER_PAGES_ENABLED"],
        );
    })
    .await
    .expect("purchased terms must remain readable with checkout stopped");
    assert!(
        !terms.contains(&format!("/read/layer/{chapter}")),
        "no link to unmounted S3 reader"
    );
    assert!(!terms.contains("SECRET-LAYER-CHAPTER-PLAIN-TEXT"));
    assert!(!terms.contains("SECRET-DRAFT-LAYER"));
    let bought_page =
        html(get(&app, &format!("{path}?purchased=1"), Some(&buyer_token)).await).await;
    assert!(bought_page.contains("Доступ к пакету сейчас действует"));
    // Store only disposable CI renderings; they are never uploaded as artifacts.
    // Browser screenshots are taken from these genuine PostgreSQL-backed Rust pages.
    if let Ok(location) = std::env::var("TOR_LAYER_VISUAL_FIXTURE_PATH") {
        let runner = std::env::var("RUNNER_TEMP").expect("CI temp directory");
        let destination = std::path::Path::new(&location);
        assert_eq!(
            destination.parent(),
            Some(std::path::Path::new(&runner)),
            "Layer visual fixture must stay inside temporary CI directory"
        );
        let fixture = serde_json::json!({
            "guest": public,
            "buyer": page,
            "library": terms,
            "purchased": bought_page,
            "layer_id": layer,
            "book_id": book,
        });
        std::fs::write(destination, serde_json::to_vec(&fixture).unwrap()).unwrap();
    }

    // A paid 30-day term must not remove the lifetime upgrade form or its
    // session-scoped CSRF/key. Verify this through the real Axum/PG route.
    let lifetime_offer = layers
        .publish_offer(
            PositiveId::new(author).unwrap(),
            PositiveId::new(layer).unwrap(),
            150,
            true,
        )
        .await
        .unwrap();
    let upgrade_reply = get(&app, &path, Some(&buyer_token)).await;
    assert_eq!(upgrade_reply.status(), StatusCode::OK);
    let upgrade_cookie = upgrade_reply
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .find_map(|value| {
            let value = value.to_str().ok()?;
            value
                .strip_prefix("tor-dev-csrf=")
                .map(|token| token.split(';').next().unwrap().to_owned())
        })
        .expect("lifetime upgrade must receive CSRF cookie");
    let upgrade_page = html(upgrade_reply).await;
    assert!(upgrade_page.contains("Подписаться бессрочно"));
    assert!(upgrade_page.contains("layer-purchase-form"));
    let upgrade_csrf = input(&upgrade_page, "csrf_token");
    assert_eq!(upgrade_csrf, upgrade_cookie);
    let upgrade_key = input(&upgrade_page, "idempotency_key");
    assert_eq!(upgrade_key.len(), 43);
    let upgrade_body = format!(
        "csrf_token={upgrade_csrf}&idempotency_key={upgrade_key}&expected_offer_id={lifetime_offer}&expected_version_id={current}&expected_price_minor=150&confirm=1"
    );
    let upgraded = form(
        &app,
        &format!("{path}/purchase"),
        &upgrade_body,
        &buyer_token,
        &upgrade_csrf,
        Some(ORIGIN),
    )
    .await;
    assert_eq!(upgraded.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        pg(
            &url,
            &format!("SELECT balance_minor FROM reader_wallet_accounts WHERE user_id={buyer}")
        ),
        175
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT COUNT(*) FROM commerce_layer_terms WHERE user_id={buyer}")
        ),
        2
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT COUNT(*) FROM reader_wallet_entries WHERE user_id={buyer} AND kind='layer_purchase'")
        ),
        2
    );

    let owned_page = html(get(&app, &path, Some(&buyer_token)).await).await;
    assert!(owned_page.contains("Этот пакет уже доступен"));
    assert!(!owned_page.contains("layer-purchase-form"));

    // Even a fresh valid key must not charge a second lifetime term.
    // The remaining balance (175) exceeds the lifetime price (150).
    let another_key = generate_session_token();
    let duplicate_body = upgrade_body.replace(&upgrade_key, &another_key);
    let duplicate = form(
        &app,
        &format!("{path}/purchase"),
        &duplicate_body,
        &buyer_token,
        &upgrade_csrf,
        Some(ORIGIN),
    )
    .await;
    assert_eq!(duplicate.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        pg(
            &url,
            &format!("SELECT balance_minor FROM reader_wallet_accounts WHERE user_id={buyer}")
        ),
        175
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT COUNT(*) FROM commerce_layer_terms WHERE user_id={buyer}")
        ),
        2
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT COUNT(*) FROM reader_wallet_entries WHERE user_id={buyer} AND kind='layer_purchase'")
        ),
        2
    );
    // S020: Layer is a publicly discoverable paid product. Its Book titles
    // must follow live age rights, not merely visibility='public'.
    let book_title = "&lt;script&gt;alert(1)&lt;/script&gt;";
    pg(
        &url,
        &format!("UPDATE books SET access_level='adult' WHERE id={book} RETURNING id"),
    );
    assert!(!html(get(&app, &path, None).await)
        .await
        .contains(book_title));
    assert!(!html(get(&app, &path, Some(&buyer_token)).await)
        .await
        .contains(book_title));
    let active_terms = tor_commerce::repositories::layer_storefront::purchased_terms(buyer, &pool)
        .await
        .unwrap();
    assert!(active_terms
        .iter()
        .all(|term| term.first_readable_chapter.is_none()));
    pg(
        &url,
        &format!("UPDATE users SET adult_enabled=TRUE WHERE id={buyer} RETURNING id"),
    );
    assert!(html(get(&app, &path, Some(&buyer_token)).await)
        .await
        .contains(book_title));
    assert!(
        tor_commerce::repositories::layer_storefront::purchased_terms(buyer, &pool)
            .await
            .unwrap()
            .iter()
            .any(|term| term.first_readable_chapter == Some(chapter))
    );

    pg(
        &url,
        &format!("UPDATE books SET access_level='pro_adult' WHERE id={book} RETURNING id"),
    );
    assert!(!html(get(&app, &path, Some(&buyer_token)).await)
        .await
        .contains(book_title));
    assert!(!html(get(&app, &path, None).await)
        .await
        .contains(book_title));
    pg(
        &url,
        &format!(
            "INSERT INTO user_level_grants(user_id,level,source,is_active)
             VALUES({buyer},'pro_adult','moderation',TRUE) RETURNING user_id"
        ),
    );
    pg(
        &url,
        &format!("UPDATE users SET adult_enabled=FALSE WHERE id={buyer} RETURNING id"),
    );
    assert!(html(get(&app, &path, Some(&buyer_token)).await)
        .await
        .contains(book_title));
    assert!(
        tor_commerce::repositories::layer_storefront::purchased_terms(buyer, &pool)
            .await
            .unwrap()
            .iter()
            .any(|term| term.first_readable_chapter == Some(chapter))
    );

    pg(
        &url,
        &format!(
            "UPDATE user_level_grants SET is_active=FALSE WHERE user_id={buyer} RETURNING user_id"
        ),
    );
    assert!(!html(get(&app, &path, Some(&buyer_token)).await)
        .await
        .contains(book_title));
    let revoked_terms = tor_commerce::repositories::layer_storefront::purchased_terms(buyer, &pool)
        .await
        .unwrap();
    assert!(revoked_terms
        .iter()
        .all(|term| term.first_readable_chapter.is_none()));
    assert_eq!(
        revoked_terms.len(),
        2,
        "revoking age must retain paid terms"
    );

    pg(
        &url,
        &format!("UPDATE books SET access_level=NULL WHERE id={book} RETURNING id"),
    );
    assert!(!html(get(&app, &path, None).await)
        .await
        .contains(book_title));
    assert!(!html(get(&app, &path, Some(&buyer_token)).await)
        .await
        .contains(book_title));
    pg(
        &url,
        &format!("UPDATE books SET access_level='basic' WHERE id={book} RETURNING id"),
    );
    assert!(html(get(&app, &path, None).await)
        .await
        .contains(book_title));

    // This test has Layer pages explicitly enabled, unlike the MinIO
    // delivery fixture. Verify the real actor-scoped HTML projection and
    // escaping after an ordinary creator deletion. The S034 suite exercises
    // the separate owner step-up and site-moderator approval HTTP workflow.
    let request_revision = pg(
        &url,
        &format!(
            "UPDATE books SET lifecycle_status='pending_deletion',
                    lifecycle_revision=lifecycle_revision+1,visibility='draft'
             WHERE id={book} RETURNING lifecycle_revision"
        ),
    );
    pg(
        &url,
        &format!(
            "INSERT INTO book_ordinary_deletion_requests
             (book_id,request_revision,owner_user_id,
              previous_lifecycle_status,previous_visibility)
             VALUES({book},{request_revision},{author},'in_progress','public')
             RETURNING book_id"
        ),
    );
    pg(
        &url,
        &format!(
            "UPDATE books SET lifecycle_status='ordinary_deleted',
                    lifecycle_revision=lifecycle_revision+1,
                    ordinary_deleted_at=clock_timestamp()
             WHERE id={book} RETURNING id"
        ),
    );
    let archive_reply = get(&app, "/me/library/layers", Some(&buyer_token)).await;
    assert_eq!(archive_reply.status(), StatusCode::OK);
    let archive_html = html(archive_reply).await;
    assert!(archive_html.contains(&format!("data-layer-archived-book-id=\"{book}\"")));
    assert!(archive_html.contains("Удалена с сайта"));
    assert!(archive_html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(!archive_html.contains("<script>alert(1)</script>"));
    let anonymous = html(get(&app, "/me/library/layers", None).await).await;
    assert!(!anonymous.contains("data-layer-archived-book-id"));
    let unrelated = html(get(&app, "/me/library/layers", Some(&stranger_token)).await).await;
    assert!(!unrelated.contains("data-layer-archived-book-id"));
    assert!(!unrelated.contains("Удалена с сайта"));
    let storefront_after_delete = html(get(&app, &path, None).await).await;
    assert!(!storefront_after_delete.contains(book_title));

    pool.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "private child on the same real Layer offer and buyer wallet"]
async fn layer_checkout_stopped_child() {
    if !isolated_env::selected_child("layer_checkout_stopped_child") {
        return;
    }
    for name in ["TOR_LAYER_CHECKOUT_ENABLED", "TOR_PAID_CHECKOUT_ENABLED"] {
        assert_eq!(std::env::var(name).as_deref(), Ok("0"));
    }
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:"));
    assert!(url.contains("@127.0.0.1:5432/") && url.ends_with("/tor_ci"));
    let fixture: serde_json::Value =
        serde_json::from_str(&std::env::var("TOR_TEST_LAYER_FIXTURE").unwrap()).unwrap();
    let layer = fixture["layer"].as_i64().unwrap();
    let buyer = fixture["buyer"].as_i64().unwrap();
    let buyer_token = fixture["buyer_token"].as_str().unwrap();
    let offer = fixture["offer"].as_i64().unwrap();
    let current = fixture["current"].as_i64().unwrap();
    assert!(layer > 0 && buyer > 0 && offer > 0 && current > 0);
    let path = format!("/layers/{layer}");
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool().clone();
    let accounts = PgAccounts::from_pool(pool.clone());
    let app = tor_web::router_with_postgres_reading_auth(
        catalog,
        PgReader::new(pool),
        accounts,
        false,
        ORIGIN.to_owned(),
    );
    match std::env::var("TOR_LAYER_PAGES_ENABLED") {
        Err(std::env::VarError::NotPresent) => {
            let response = get(&app, &path, None).await;
            assert_eq!(response.status(), StatusCode::OK);
            let read_only_offer = html(response).await;
            assert!(read_only_offer.contains("Покупка временно отключена"));
            assert!(!read_only_offer.contains("layer-purchase-form"));
            assert!(!read_only_offer.contains("SECRET-DRAFT-LAYER"));
            let library = get(&app, "/me/library", Some(buyer_token)).await;
            assert_eq!(library.status(), StatusCode::OK);
            assert!(html(library).await.contains("href=\"/me/library/layers\""));
            let csrf = generate_session_token();
            let command_key = generate_session_token();
            let fields = format!(
                "csrf_token={csrf}&idempotency_key={command_key}&expected_offer_id={offer}&expected_version_id={current}&expected_price_minor=125&confirm=1"
            );
            assert_eq!(
                form(
                    &app,
                    &format!("{path}/purchase"),
                    &fields,
                    buyer_token,
                    &csrf,
                    Some(ORIGIN)
                )
                .await
                .status(),
                StatusCode::NOT_FOUND
            );
            assert_eq!(
                pg(
                    &url,
                    &format!(
                        "SELECT balance_minor FROM reader_wallet_accounts WHERE user_id={buyer}"
                    )
                ),
                450
            );
        }
        Ok(value) if value == "0" => {
            assert_eq!(get(&app, &path, None).await.status(), StatusCode::NOT_FOUND);
            assert_eq!(
                get(&app, "/me/library/layers", Some(buyer_token))
                    .await
                    .status(),
                StatusCode::NOT_FOUND
            );
        }
        _ => panic!("unexpected Layer page setting"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "private child after a real Layer purchase"]
async fn layer_historical_read_only_child() {
    if !isolated_env::selected_child("layer_historical_read_only_child") {
        return;
    }
    for name in ["TOR_LAYER_CHECKOUT_ENABLED", "TOR_PAID_CHECKOUT_ENABLED"] {
        assert_eq!(std::env::var(name).as_deref(), Ok("0"));
    }
    assert_eq!(std::env::var_os("TOR_LAYER_PAGES_ENABLED"), None);
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:"));
    assert!(url.contains("@127.0.0.1:5432/") && url.ends_with("/tor_ci"));
    let buyer_token = std::env::var("TOR_TEST_LAYER_BUYER").unwrap();
    let chapter: i64 = std::env::var("TOR_TEST_LAYER_CHAPTER")
        .unwrap()
        .parse()
        .unwrap();
    assert!(chapter > 0);
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool().clone();
    let accounts = PgAccounts::from_pool(pool.clone());
    let app = tor_web::router_with_postgres_reading_auth(
        catalog,
        PgReader::new(pool),
        accounts,
        false,
        ORIGIN.to_owned(),
    );
    let historical = get(&app, "/me/library/layers", Some(&buyer_token)).await;
    assert_eq!(historical.status(), StatusCode::OK);
    let historical = html(historical).await;
    assert!(historical.contains("Пакет &lt;b&gt;автора&lt;/b&gt;"));
    assert!(historical.contains("Доступен"));
    assert!(!historical.contains(&format!("/read/layer/{chapter}")));
}
