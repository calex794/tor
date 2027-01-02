//! S036: full administrator support refund, no buyer self-service.
//! Integration tests run only on disposable PostgreSQL tor_ci.
#![forbid(unsafe_code)]
use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    response::Response,
    Router,
};
use std::{
    num::NonZeroU32,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, hash_password, session_token_digest},
};
use tor_books::repositories::PgCatalog;
use tor_commerce::{
    domain::money::{CheckoutRepository, IdempotencyKey, MoneyMinor, PurchaseCommand, WalletId},
    repositories::checkout::PgCheckout,
};
use tor_contracts::paid_delivery::{ChapterVersionRef, PositiveId};
use tor_reading::repositories::PgReader;
use tower::ServiceExt;

#[path = "support/enot_visual_fixture.rs"]
mod enot_visual_fixture;

const ORIGIN: &str = "http://127.0.0.1:3098";

fn pg(url: &str, sql: &str) -> String {
    assert!(url.ends_with("/tor_ci"), "never use a retained database");
    let result = Command::new("psql")
        .env(
            "PGOPTIONS",
            "-c statement_timeout=15000 -c lock_timeout=5000",
        )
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
        .expect("psql is required for disposable financial acceptance");
    assert!(
        result.status.success(),
        "refund fixture SQL failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
}

async fn request(
    app: &Router,
    method: &str,
    path: &str,
    cookie: &str,
    origin: &str,
    form: &str,
) -> Response {
    let request = Request::builder()
        .uri(path)
        .method(method)
        .header(header::COOKIE, cookie)
        .header(header::ORIGIN, origin)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(form.to_owned()))
        .unwrap();
    app.clone().oneshot(request).await.unwrap()
}

async fn html(response: Response) -> String {
    let bytes = to_bytes(response.into_body(), 128 * 1024).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn hidden(markup: &str, name: &str) -> String {
    let marker = format!("name=\"{name}\" value=\"");
    markup
        .split_once(&marker)
        .expect("expected hidden form field")
        .1
        .split_once('"')
        .expect("quoted field")
        .0
        .to_owned()
}

fn app(accounts: PgAccounts, catalog: PgCatalog) -> Router {
    let reader = PgReader::new(catalog.pool());
    tor_web::router_with_postgres_reading_auth(catalog, reader, accounts, false, ORIGIN.to_owned())
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL tor_ci"]
async fn s036_refunds_not_routed_to_buyer() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.ends_with("/tor_ci"));
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let accounts = PgAccounts::from_pool(catalog.pool());
    let site = app(accounts, catalog);
    assert_eq!(
        request(
            &site,
            "POST",
            "/odmen/finance/refunds/reject",
            "",
            ORIGIN,
            ""
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    for method in ["GET", "POST"] {
        assert_eq!(
            request(&site, method, "/me/refunds", "", ORIGIN, "purchase_id=1")
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires isolated PostgreSQL, explicit support refund administrator opt-in"]
async fn s036_admin_support_search_exact_purchase_prepare_approve_and_replay() {
    assert_eq!(
        std::env::var("TOR_PAID_CHECKOUT_ENABLED").as_deref(),
        Ok("1")
    );
    assert_eq!(
        std::env::var("TOR_ADMIN_SUPPORT_REFUNDS_ENABLED").as_deref(),
        Ok("1")
    );
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.ends_with("/tor_ci"));
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool().clone();
    let accounts = PgAccounts::from_pool(pool.clone());
    let token = generate_session_token();
    let outsider_token = generate_session_token();
    let csrf = generate_session_token();
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let buyer_password = generate_session_token();
    let outsider_password = generate_session_token();
    let wrong_password = generate_session_token();
    let buyer = accounts
        .register_with_session(
            &format!("s036-buyer-{nonce}@example.invalid"),
            "Refund buyer",
            &hash_password(&buyer_password).unwrap(),
            &session_token_digest(&token),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let outsider = accounts
        .register_with_session(
            &format!("s036-other-{nonce}@example.invalid"),
            "Other buyer",
            &hash_password(&outsider_password).unwrap(),
            &session_token_digest(&outsider_token),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    pg(
        &url,
        &format!("INSERT INTO reader_wallet_accounts(user_id,balance_minor,currency) VALUES({buyer},1000,'RUB')"),
    );
    let owner: i64 = pg(
        &url,
        &format!(
            "INSERT INTO users(email_normalized,display_name,password_hash)
             VALUES('s036-author-{nonce}@example.invalid','Author','$argon2id$ci') RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let book: i64 = pg(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:s036:book:{nonce}','ru','Книга <script>x</script>','public',{owner},'basic')
             RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let chapter: i64 = pg(
        &url,
        &format!(
            "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
             VALUES({book},1,'Глава <img>','public','paid',300) RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let version: i64 = pg(
        &url,
        &format!(
            "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
             VALUES({chapter},1,'Paid body') RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    pg(
        &url,
        &format!(
            "INSERT INTO chapter_publications(chapter_id,version_id) VALUES({chapter},{version})"
        ),
    );
    // No approved consumer refund policy: only the support-linked,
    // administrator-authorized exception can reverse this exact purchase.
    let legal = format!("ci:s036:unapproved:{nonce}");
    let terms = format!("ci:s036:terms:{nonce}");
    pg(
        &url,
        &format!(
            "INSERT INTO finance_revenue_terms
             (book_id,policy_version,platform_fee_bps,refund_policy_version,refund_window_seconds)
             VALUES({book},'{terms}',2000,'{legal}',86400)"
        ),
    );
    pg(
        &url,
        &format!(
            "INSERT INTO finance_revenue_term_states(book_id,policy_version)
             VALUES({book},'{terms}')"
        ),
    );
    let key = IdempotencyKey::parse(&format!("{}8", "S".repeat(42))).unwrap();
    let command = PurchaseCommand::new(
        PositiveId::new(buyer).unwrap(),
        WalletId::new(buyer).unwrap(),
        ChapterVersionRef {
            chapter_id: PositiveId::new(chapter).unwrap(),
            version_id: PositiveId::new(version).unwrap(),
        },
        MoneyMinor::new(300).unwrap(),
        key,
    )
    .unwrap();
    let purchase = PgCheckout::new(pool)
        .with_creator_posting(true)
        .checkout_once(&command)
        .await
        .unwrap()
        .purchase_id
        .get();

    let site = app(accounts, catalog);
    let buyer_cookie = format!("tor-dev-session={token}; tor-dev-csrf={csrf}");
    let admin_cookie = format!("tor-dev-session={outsider_token}; tor-dev-csrf={csrf}");
    assert_ne!(buyer, outsider);
    for method in ["GET", "POST"] {
        assert_eq!(
            request(
                &site,
                method,
                "/me/refunds",
                &buyer_cookie,
                ORIGIN,
                "purchase_id=1"
            )
            .await
            .status(),
            StatusCode::NOT_FOUND
        );
    }
    let chat: i64 = pg(
        &url,
        &format!(
            "INSERT INTO support_conversations(requester_user_id)
             VALUES({buyer}) RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    pg(
        &url,
        &format!(
            "INSERT INTO support_messages
             (conversation_id,sender_kind,sender_scope,sender_user_id,body)
             VALUES({chat},'user','user:{buyer}',{buyer},'Прошу рассмотреть возврат')"
        ),
    );
    let detail_path = format!("/odmen/finance/refunds/user/{buyer}");
    assert_eq!(
        request(&site, "GET", &detail_path, &buyer_cookie, ORIGIN, "")
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(&site, "GET", &detail_path, "", ORIGIN, "")
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    pg(
        &url,
        &format!(
            "INSERT INTO account_roles(user_id,role,is_active)
             VALUES({outsider},'administrator',true)
             ON CONFLICT(user_id,role) DO UPDATE SET is_active=true"
        ),
    );
    let search = request(
        &site,
        "GET",
        "/odmen/finance/refunds?q=Refund",
        &admin_cookie,
        ORIGIN,
        "",
    )
    .await;
    assert_eq!(search.status(), StatusCode::OK);
    assert_eq!(search.headers()[header::CACHE_CONTROL], "no-store");
    let search_html = html(search).await;
    assert!(search_html.contains(&format!("user/{buyer}")));
    assert!(search_html.contains("admin-table--users"));
    assert!(search_html.contains(r#"aria-label="Результаты поиска покупателей""#));
    let detail = request(&site, "GET", &detail_path, &admin_cookie, ORIGIN, "").await;
    assert_eq!(detail.status(), StatusCode::OK);
    assert_eq!(detail.headers()["x-robots-tag"], "noindex, nofollow");
    let markup = html(detail).await;
    assert!(markup.contains(&format!("Покупка №{purchase}")));
    assert!(markup.contains("&lt;script&gt;"));
    assert!(!markup.contains("<script>x</script>"));
    assert!(markup.contains(&format!("/odmen/support/{chat}")));
    assert!(markup.contains("action=\"/odmen/finance/refunds/prepare\""));
    assert_eq!(hidden(&markup, "queue_return"), format!("buyer:{buyer}:0"));
    enot_visual_fixture::capture(
        &site,
        &admin_cookie,
        &[("/odmen/finance/refunds/user/{id}", &detail_path)],
    )
    .await;
    let embedded_path = format!(
        "/odmen/users?q=Refund%26reader&sort=name&size=50&user_id={buyer}&tab=finance&purchase_before={}",
        purchase + 1
    );
    let context = format!("account:{}", embedded_path.strip_prefix("/odmen/users?").unwrap());
    let encoded_context = context
        .replace('%', "%25")
        .replace('&', "%26")
        .replace('=', "%3D");
    for (cookie, expected) in [
        ("", StatusCode::UNAUTHORIZED),
        (buyer_cookie.as_str(), StatusCode::FORBIDDEN),
    ] {
        let response = request(&site, "GET", &embedded_path, cookie, ORIGIN, "").await;
        assert_eq!(response.status(), expected);
    }
    let audit_sql = format!(
        "SELECT count(*) FROM finance_direct_refund_admin_access_audit
         WHERE admin_user_id={outsider} AND action='view_purchases' AND before_id={buyer}"
    );
    let before_audit: i64 = pg(&url, &audit_sql).parse().unwrap();
    let embedded = request(&site, "GET", &embedded_path, &admin_cookie, ORIGIN, "").await;
    assert_eq!(embedded.status(), StatusCode::OK);
    assert_eq!(embedded.headers()[header::CACHE_CONTROL], "no-store");
    let embedded = html(embedded).await;
    assert!(embedded.contains("admin-user-tabs"));
    assert!(embedded.contains("admin-user-finance"));
    assert!(embedded.contains(&format!("Покупка №{purchase}")));
    assert!(embedded.contains("&lt;script&gt;"));
    assert!(!embedded.contains("<script>x</script>"));
    assert!(embedded.contains(&format!(r#"name="buyer_id" value="{buyer}""#)));
    assert!(embedded.contains(&format!(r#"name="purchase_id" value="{purchase}""#)));
    assert_eq!(hidden(&embedded, "queue_return"), context.replace('&', "&amp;"));
    assert!(embedded.contains(&format!("/odmen/support/{chat}")));
    assert_eq!(pg(&url, &audit_sql), (before_audit + 1).to_string());
    let other_path = format!("/odmen/users?user_id={outsider}&tab=finance");
    let other = request(&site, "GET", &other_path, &admin_cookie, ORIGIN, "").await;
    assert_eq!(other.status(), StatusCode::OK);
    assert!(!html(other).await.contains(&format!("Покупка №{purchase}")));
    let invalid = embedded_path.replace(&format!("purchase_before={}", purchase + 1), "purchase_before=0");
    assert_eq!(
        request(&site, "GET", &invalid, &admin_cookie, ORIGIN, "").await.status(),
        StatusCode::BAD_REQUEST
    );
    let command_key = hidden(&markup, "command_key");
    let body = format!(
        "buyer_id={buyer}&purchase_id={purchase}&conversation_id={chat}&command_key={command_key}&csrf_token={csrf}&reason=Support+goodwill"
    );
    assert_eq!(
        request(
            &site,
            "POST",
            "/odmen/finance/refunds/prepare",
            &buyer_cookie,
            ORIGIN,
            &body
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(
            &site,
            "POST",
            "/odmen/finance/refunds/prepare",
            &admin_cookie,
            "https://evil.invalid",
            &body
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(
            &site,
            "POST",
            "/odmen/finance/refunds/prepare",
            &admin_cookie,
            ORIGIN,
            &body.replace(&csrf, "invalid")
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(
            &site,
            "POST",
            "/odmen/finance/refunds/prepare",
            &admin_cookie,
            ORIGIN,
            &body.replace(
                &format!("conversation_id={chat}"),
                "conversation_id=9999999999"
            )
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    for invalid in [
        "https%3A%2F%2Fevil.invalid".to_owned(),
        format!("buyer:{outsider}:0"),
    ] {
        let malformed = format!("{body}&queue_return={invalid}");
        assert_eq!(
            request(
                &site, "POST", "/odmen/finance/refunds/prepare", &admin_cookie, ORIGIN, &malformed,
            ).await.status(),
            StatusCode::BAD_REQUEST
        );
    }
    let embedded_body = format!("{body}&queue_return={encoded_context}");
    let prepared = request(
        &site, "POST", "/odmen/finance/refunds/prepare", &admin_cookie, ORIGIN, &embedded_body,
    ).await;
    assert_eq!(prepared.status(), StatusCode::SEE_OTHER);
    assert_eq!(prepared.headers()[header::LOCATION], embedded_path.as_str());
    assert_eq!(
        request(
            &site,
            "POST",
            "/odmen/finance/refunds/prepare",
            &admin_cookie,
            ORIGIN,
            &body
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM finance_support_refund_intents WHERE purchase_id={purchase}"
            )
        ),
        "1"
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT balance_minor FROM reader_wallet_accounts WHERE user_id={buyer}")
        ),
        "700"
    );
    let request_id = pg(
        &url,
        &format!(
            "SELECT request_id FROM finance_support_refund_intents WHERE purchase_id={purchase}"
        ),
    );
    let queue_path = format!("/odmen/finance/refunds?purchase_id={purchase}");
    let queue_audit = format!(
        "SELECT count(*) FROM finance_direct_refund_admin_access_audit
         WHERE admin_user_id={outsider} AND action='list_refunds'"
    );
    let prior_queue_audit: i64 = pg(&url, &queue_audit).parse().unwrap();
    let queue = request(&site, "GET", &queue_path, &admin_cookie, ORIGIN, "").await;
    assert_eq!(queue.status(), StatusCode::OK);
    assert_eq!(queue.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(queue.headers()["x-robots-tag"], "noindex, nofollow");
    let queue = html(queue).await;
    assert!(queue.contains(&format!("id=\"refund-{request_id}\"")));
    assert!(queue.contains(&format!("Покупка №{purchase}")));
    assert!(queue.contains(&format!("/odmen/support/{chat}")));
    assert!(queue.contains("&lt;script&gt;"));
    assert!(!queue.contains("<script>x</script>"));
    assert!(queue.contains("action=\"/odmen/finance/refunds/approve\""));
    assert!(queue.contains("name=\"current_password\""));
    assert!(queue.contains(&format!("name=\"queue_return\" value=\"pending:{purchase}:0:0\"")));
    let older_path = format!("{queue_path}&before={request_id}");
    let older = html(request(&site, "GET", &older_path, &admin_cookie, ORIGIN, "").await).await;
    assert!(older.contains("Первая страница"));
    assert!(!older.contains(&format!("id=\"refund-{request_id}\"")));
    assert_eq!(pg(&url, &queue_audit), (prior_queue_audit + 1).to_string());
    let history_path = format!("/odmen/finance/refunds?tab=history&kind=refund&user_id={buyer}");
    let history_audit: i64 = pg(&url, &queue_audit).parse().unwrap();
    let pending_history = request(&site, "GET", &history_path, &admin_cookie, ORIGIN, "").await;
    assert_eq!(pending_history.status(), StatusCode::OK);
    assert_eq!(pending_history.headers()[header::CACHE_CONTROL], "no-store");
    let pending_history = html(pending_history).await;
    assert!(!pending_history.contains(&format!("id=\"finance-refund-{request_id}\"")));
    assert_eq!(pg(&url, &queue_audit), (history_audit + 1).to_string());
    assert_eq!(
        request(&site, "GET", &history_path, &buyer_cookie, ORIGIN, "").await.status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(&site, "GET", &history_path, "", ORIGIN, "").await.status(),
        StatusCode::UNAUTHORIZED
    );
    let approved_path = format!("{queue_path}&status=approved");
    let filtered = html(request(&site, "GET", &approved_path, &admin_cookie, ORIGIN, "").await).await;
    assert!(!filtered.contains(&format!("id=\"refund-{request_id}\"")));
    for (cookie, expected) in [
        ("", StatusCode::UNAUTHORIZED),
        (buyer_cookie.as_str(), StatusCode::FORBIDDEN),
    ] {
        assert_eq!(
            request(&site, "GET", &queue_path, cookie, ORIGIN, "").await.status(),
            expected
        );
    }
    for path in [
        "/odmen/finance/refunds?status=invalid",
        "/odmen/finance/refunds?purchase_id=0",
        "/odmen/finance/refunds?before=0",
        "/odmen/finance/refunds?before=1&after=2",
        "/odmen/finance/refunds?tab=history&history_before=1:1:1&history_after=2:1:1",
    ] {
        assert_eq!(
            request(&site, "GET", path, &admin_cookie, ORIGIN, "").await.status(),
            StatusCode::BAD_REQUEST
        );
    }
    let ready = html(request(&site, "GET", &detail_path, &admin_cookie, ORIGIN, "").await).await;
    let embedded = html(request(&site, "GET", &embedded_path, &admin_cookie, ORIGIN, "").await).await;
    assert!(embedded.contains("action=\"/odmen/finance/refunds/approve\""));
    assert!(embedded.contains("name=\"current_password\""));
    assert_eq!(hidden(&embedded, "queue_return"), context.replace('&', "&amp;"));
    assert_eq!(hidden(&ready, "queue_return"), format!("buyer:{buyer}:0"));
    assert!(ready.contains("action=\"/odmen/finance/refunds/approve\""));
    let rejection_enabled =
        std::env::var("TOR_REFUND_REJECTION_HTTP_ENABLED").as_deref() == Ok("1");
    assert_eq!(
        ready.contains("action=\"/odmen/finance/refunds/reject\""),
        rejection_enabled
    );
    let rejection = format!(
        "csrf_token={csrf}&request_id={request_id}&expected_revision=1&reason=Denied+support+request&current_password={outsider_password}&queue_return=pending:{purchase}:0:0"
    );
    if rejection_enabled {
        for (cookie, origin, form, status) in [
            ("", ORIGIN, rejection.clone(), StatusCode::UNAUTHORIZED),
            (
                buyer_cookie.as_str(),
                ORIGIN,
                rejection.clone(),
                StatusCode::FORBIDDEN,
            ),
            (
                admin_cookie.as_str(),
                "https://evil.invalid",
                rejection.clone(),
                StatusCode::FORBIDDEN,
            ),
            (
                admin_cookie.as_str(),
                ORIGIN,
                rejection.replace(&csrf, "invalid"),
                StatusCode::FORBIDDEN,
            ),
            (
                admin_cookie.as_str(),
                ORIGIN,
                rejection.replace(&outsider_password, &wrong_password),
                StatusCode::UNAUTHORIZED,
            ),
            (
                admin_cookie.as_str(),
                ORIGIN,
                rejection.replace("expected_revision=1", "expected_revision=2"),
                StatusCode::CONFLICT,
            ),
        ] {
            assert_eq!(
                request(
                    &site,
                    "POST",
                    "/odmen/finance/refunds/reject",
                    cookie,
                    origin,
                    &form
                )
                .await
                .status(),
                status
            );
        }
        let denied = request(
            &site,
            "POST",
            "/odmen/finance/refunds/reject",
            &admin_cookie,
            ORIGIN,
            &rejection.replace(&format!("pending:{purchase}:0:0"), &encoded_context),
        )
        .await;
        assert_eq!(denied.status(), StatusCode::OK);
        let denied = html(denied).await;
        assert!(denied.contains("Финансовые операции не выполнялись"));
        assert!(denied.contains(&embedded_path.replace('&', "&amp;")));
        let replay = request(
            &site,
            "POST",
            "/odmen/finance/refunds/reject",
            &admin_cookie,
            ORIGIN,
            &rejection,
        )
        .await;
        assert_eq!(replay.status(), StatusCode::OK);
        assert!(html(replay).await.contains("Повтор решения"));
        assert_eq!(
            pg(&url, &format!("SELECT state || '/' || revision FROM finance_direct_refund_requests WHERE id={request_id}")),
            "rejected/2"
        );
        assert_eq!(
            pg(
                &url,
                &format!("SELECT balance_minor FROM reader_wallet_accounts WHERE user_id={buyer}")
            ),
            "700"
        );
        for table in [
            "finance_direct_refund_postings",
            "chapter_purchase_revocations",
        ] {
            assert_eq!(
                pg(
                    &url,
                    &format!("SELECT count(*) FROM {table} WHERE purchase_id={purchase}")
                ),
                "0"
            );
        }
        let after =
            html(request(&site, "GET", &detail_path, &admin_cookie, ORIGIN, "").await).await;
        assert!(!after.contains("action=\"/odmen/finance/refunds/reject\""));
        let rejected_path = format!("{queue_path}&status=rejected");
        let rejected =
            html(request(&site, "GET", &rejected_path, &admin_cookie, ORIGIN, "").await).await;
        assert!(rejected.contains(&format!("id=\"refund-{request_id}\"")));
        assert!(rejected.contains("Denied support request"));
        let history =
            html(request(&site, "GET", &history_path, &admin_cookie, ORIGIN, "").await).await;
        assert!(history.contains(&format!("id=\"finance-refund-{request_id}\"")));
        assert!(history.contains("По этому решению проводки нет"));
        assert!(history.contains("Denied support request"));
        assert!(!rejected.contains("action=\"/odmen/finance/refunds/approve\""));
        assert!(!rejected.contains("action=\"/odmen/finance/refunds/reject\""));
        let approval = rejection.replace("Denied+support+request", "Approved+support+goodwill");
        assert_eq!(
            request(
                &site,
                "POST",
                "/odmen/finance/refunds/approve",
                &admin_cookie,
                ORIGIN,
                &approval
            )
            .await
            .status(),
            StatusCode::CONFLICT
        );
        pg(&url, &format!("UPDATE account_roles SET is_active=false WHERE user_id={outsider} AND role='administrator'"));
        assert_eq!(
            request(
                &site,
                "POST",
                "/odmen/finance/refunds/reject",
                &admin_cookie,
                ORIGIN,
                &rejection
            )
            .await
            .status(),
            StatusCode::FORBIDDEN
        );
        return;
    }
    assert_eq!(
        request(
            &site,
            "POST",
            "/odmen/finance/refunds/reject",
            &admin_cookie,
            ORIGIN,
            &rejection
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    let approval = format!(
        "csrf_token={csrf}&request_id={request_id}&expected_revision=1&reason=Approved+support+goodwill&current_password={outsider_password}&queue_return=pending:{purchase}:0:0"
    );
    assert_eq!(
        request(
            &site,
            "POST",
            "/odmen/finance/refunds/approve",
            &admin_cookie,
            "https://evil.invalid",
            &approval
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(
            &site,
            "POST",
            "/odmen/finance/refunds/approve",
            &admin_cookie,
            ORIGIN,
            &approval.replace(&outsider_password, &wrong_password)
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );
    let accepted = request(
        &site,
        "POST",
        "/odmen/finance/refunds/approve",
        &admin_cookie,
        ORIGIN,
        &approval.replace(&format!("pending:{purchase}:0:0"), &encoded_context),
    )
    .await;
    assert_eq!(accepted.status(), StatusCode::OK);
    let accepted_html = html(accepted).await;
    assert!(accepted_html.contains("Внутренний возврат"));
    assert!(accepted_html.contains(&embedded_path.replace('&', "&amp;")));
    let approved =
        html(request(&site, "GET", &approved_path, &admin_cookie, ORIGIN, "").await).await;
    assert!(approved.contains(&format!("id=\"refund-{request_id}\"")));
    assert!(approved.contains("Approved support goodwill"));
    let history = request(&site, "GET", &history_path, &admin_cookie, ORIGIN, "").await;
    assert_eq!(history.status(), StatusCode::OK);
    assert_eq!(history.headers()["x-robots-tag"], "noindex, nofollow");
    let history = html(history).await;
    assert!(history.contains(&format!("id=\"finance-refund-{request_id}\"")));
    assert!(history.contains("Зачислено во внутренний кошелёк: 3 PC"));
    assert!(history.contains("Approved support goodwill"));
    assert!(history.contains(r#"href="/odmen/finance/refunds?tab=history" aria-current="page""#));
    assert!(!history.contains("name=\"current_password\""));
    assert!(!approved.contains("action=\"/odmen/finance/refunds/approve\""));
    assert_eq!(
        pg(
            &url,
            &format!("SELECT balance_minor FROM reader_wallet_accounts WHERE user_id={buyer}")
        ),
        "1000"
    );
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM chapter_purchase_revocations WHERE purchase_id={purchase}"
            )
        ),
        "1"
    );
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM finance_direct_refund_postings WHERE purchase_id={purchase}"
            )
        ),
        "1"
    );
    let replay = request(
        &site,
        "POST",
        "/odmen/finance/refunds/approve",
        &admin_cookie,
        ORIGIN,
        &approval,
    )
    .await;
    assert_eq!(replay.status(), StatusCode::OK);
    let replay = html(replay).await;
    assert!(replay.contains("Повторное подтверждение"));
    assert!(replay.contains(&format!("/odmen/finance/refunds?status=pending&amp;purchase_id={purchase}")));
    assert_eq!(
        pg(&url,&format!("SELECT count(*) FROM reader_wallet_entries WHERE purchase_id={purchase} AND kind='chapter_refund'")),
        "1"
    );
    assert_eq!(
        pg(&url,&format!("SELECT count(*) FROM admin_action_audit WHERE action='finance.refund.approve' AND resource_id={purchase}")),
        "1"
    );
    pg(&url,&format!("UPDATE account_roles SET is_active=false WHERE user_id={outsider} AND role='administrator'"));
    assert_eq!(
        request(&site, "GET", &detail_path, &admin_cookie, ORIGIN, "")
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(&site, "GET", &embedded_path, &admin_cookie, ORIGIN, "")
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(&site, "GET", &queue_path, &admin_cookie, ORIGIN, "")
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(&site, "GET", &history_path, &admin_cookie, ORIGIN, "")
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
}
