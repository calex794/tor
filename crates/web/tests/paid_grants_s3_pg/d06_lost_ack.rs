//! D-06: a committed first protected grant is not proof of client delivery.
//! This helper models a lost HTTP response after Axum has finished handling
//! the request. It does not claim to simulate a real socket disconnect or S3 GET.
use super::*;

fn grant_evidence_sql(purchase_id: i64, buyer: i64) -> String {
    format!(
        "SELECT object_kind || '|' || granted_at::text \
         FROM chapter_purchase_first_exposures \
         WHERE purchase_id={purchase_id} AND user_id={buyer}"
    )
}

fn financial_snapshot_sql(purchase_id: i64, buyer: i64) -> String {
    format!(
        "SELECT balance_minor::text || '|' || \
             (SELECT COUNT(*) FROM reader_wallet_entries \
              WHERE purchase_id={purchase_id})::text || '|' || \
             (SELECT COUNT(*) FROM library_purchased_chapters \
              WHERE purchase_id={purchase_id})::text \
         FROM reader_wallet_accounts WHERE user_id={buyer}"
    )
}

/// The handler returns 200, but the simulated client discards the complete
/// response without decoding the key or performing the signed S3 GET.
/// The database evidence still records issuance before client consumption.
pub(super) async fn discard_first_response(
    app: &Router,
    url: &str,
    buyer: i64,
    chapter: i64,
    purchase_id: i64,
    buyer_cookie: &str,
    csrf: &str,
) -> (String, String) {
    let evidence_sql = grant_evidence_sql(purchase_id, buyer);
    let money_sql = financial_snapshot_sql(purchase_id, buyer);
    assert_eq!(
        pg(url, &evidence_sql),
        "",
        "checkout must not mark the purchased chapter as opened"
    );
    let before = pg(url, &money_sql);

    let response = post_grant(app, chapter, Some(buyer_cookie), Some(csrf), ORIGIN, "{}").await;
    assert_eq!(response.status(), StatusCode::OK);
    drop(response); // No client JSON parse, key use, ciphertext GET or decryption.

    let marker = pg(url, &evidence_sql);
    assert!(
        marker.starts_with("chapter|"),
        "issuer recorded a grant even though the response was discarded"
    );
    assert_eq!(pg(url, &money_sql), before, "grant must not move money");
    (marker, before)
}

/// A later successful retry delivers the same pinned edition without
/// overwriting first issuance or performing another charge.
pub(super) fn assert_retry_preserves_evidence(
    url: &str,
    buyer: i64,
    purchase_id: i64,
    original: &(String, String),
) {
    assert_eq!(
        pg(url, &grant_evidence_sql(purchase_id, buyer)),
        original.0,
        "first grant timestamp and object kind are immutable"
    );
    assert_eq!(
        pg(url, &financial_snapshot_sql(purchase_id, buyer)),
        original.1,
        "retry must not duplicate purchase, entitlement or wallet entry"
    );
}

pub(super) async fn assert_purchase_list_bound_to_buyer(
    app: &Router,
    chapter: i64,
    purchase_id: i64,
    buyer_cookie: &str,
    stranger_cookie: &str,
    csrf: &str,
) {
    let stranger_list = private_get(app, "/me/purchases", Some(stranger_cookie)).await;
    assert_eq!(stranger_list.status(), StatusCode::OK);
    assert!(
        !html_body(stranger_list)
            .await
            .contains(&format!("purchase_id={purchase_id}")),
        "another account cannot enumerate purchases"
    );
    let owned_list = private_get(app, "/me/purchases", Some(buyer_cookie)).await;
    assert_eq!(owned_list.status(), StatusCode::OK);
    assert_eq!(owned_list.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(owned_list.headers()[header::REFERRER_POLICY], "no-referrer");
    assert_eq!(owned_list.headers()["x-robots-tag"], "noindex");
    assert!(html_body(owned_list)
        .await
        .contains(&format!("/read/paid/{chapter}?purchase_id={purchase_id}")));
    let ordinary_library = private_get(app, "/me/library", Some(buyer_cookie)).await;
    assert_eq!(ordinary_library.status(), StatusCode::OK);
    assert!(html_body(ordinary_library)
        .await
        .contains("href=\"/me/purchases\""));
    assert_eq!(
        post_grant(
            app,
            chapter,
            Some(stranger_cookie),
            Some(csrf),
            ORIGIN,
            &json!({"purchase_id":purchase_id.to_string()}).to_string(),
        )
        .await
        .status(),
        StatusCode::FORBIDDEN,
        "another actor cannot reuse the buyer's purchase ID"
    );
}

pub(super) async fn verify_isolated_buyer(
    app: &Router,
    url: &str,
    accounts: &PgAccounts,
    chapter: i64,
    version: i64,
    csrf: &str,
) -> UpgradeBuyer {
    use tor_commerce::{
        domain::money::{
            CheckoutRepository, IdempotencyKey, MoneyMinor, PurchaseCommand, WalletId,
        },
        repositories::checkout::PgCheckout,
    };

    // Isolate all successful signing from the existing main buyer, which
    // deliberately runs close to the 12/min rate limit in later 403 checks.
    let (buyer, cookie) = user(accounts, "s034-minio-d06-lost-ack@tor-ci.example").await;
    pg(
        url,
        &format!(
            "INSERT INTO reader_wallet_accounts(user_id,balance_minor,currency) \
             VALUES({buyer},600,'RUB')"
        ),
    );
    let catalog = PgCatalog::connect(url).await.unwrap();
    let receipt = PgCheckout::new(catalog.pool().clone())
        .checkout_once(
            &PurchaseCommand::new(
                PositiveId::new(buyer).unwrap(),
                WalletId::new(buyer).unwrap(),
                ChapterVersionRef {
                    chapter_id: PositiveId::new(chapter).unwrap(),
                    version_id: PositiveId::new(version).unwrap(),
                },
                MoneyMinor::new(175).unwrap(),
                IdempotencyKey::parse(&format!("{}8", "K".repeat(42))).unwrap(),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    assert!(!receipt.replayed);
    let purchase_id = receipt.purchase_id.get();

    // Axum returns 200; the client discards the entire body and never issues
    // a signed S3 GET. The issuer marker is nevertheless durable.
    let original =
        discard_first_response(app, url, buyer, chapter, purchase_id, &cookie, csrf).await;
    let response = post_grant(app, chapter, Some(&cookie), Some(csrf), ORIGIN, "{}").await;
    assert_eq!(response.status(), StatusCode::OK);
    let grant = decode(response).await;
    assert_eq!(grant["version_id"], version.to_string());
    assert_retry_preserves_evidence(url, buyer, purchase_id, &original);
    UpgradeBuyer {
        buyer,
        cookie,
        purchase_id,
        chapter,
        version,
        original,
    }
}

/// Separate from the main V1 reader, who must keep reading the old text.
pub(super) struct UpgradeBuyer {
    buyer: i64,
    cookie: String,
    purchase_id: i64,
    chapter: i64,
    version: i64,
    original: (String, String),
}

impl UpgradeBuyer {
    async fn submit(
        &self,
        app: &Router,
        session: &str,
        tokens: (&str, &str),
        origin: &str,
        offered: i64,
    ) -> Response {
        let form = format!(
            "csrf_token={}&purchase_id={}&chapter_id={}&previous_version_id={}&offered_version_id={}",
            tokens.1, self.purchase_id, self.chapter, self.version, offered
        );
        let request = Request::builder()
            .uri("/me/purchases/upgrade")
            .method("POST")
            .header(header::ORIGIN, origin)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(
                header::COOKIE,
                format!("tor-dev-session={session}; tor-dev-csrf={}", tokens.0),
            )
            .body(Body::from(form))
            .unwrap();
        app.clone().oneshot(request).await.unwrap()
    }

    pub(super) async fn confirm_new_edition(
        self,
        app: &Router,
        url: &str,
        csrf: &str,
        stranger: &str,
        offered: i64,
    ) {
        let list = private_get(app, "/me/purchases", Some(&self.cookie)).await;
        assert_eq!(list.status(), StatusCode::OK);
        assert_eq!(list.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(list.headers()[header::REFERRER_POLICY], "same-origin");
        let page = html_body(list).await;
        assert!(page.contains("Есть новая версия · редакция 2"));
        assert!(page.contains("Обновить бесплатно"));
        assert!(page.contains(&format!(r#"name="offered_version_id" value="{offered}""#)));
        assert!(!page.contains("New V2, not purchased"));
        let tokens = (csrf, csrf);
        assert_eq!(
            self.submit(app, stranger, tokens, ORIGIN, offered)
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            self.submit(app, &self.cookie, (csrf, "invalid"), ORIGIN, offered)
                .await
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            self.submit(app, &self.cookie, tokens, "https://other.invalid", offered)
                .await
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            self.submit(app, &self.cookie, tokens, ORIGIN, self.version)
                .await
                .status(),
            StatusCode::CONFLICT
        );
        let cookie = Some(self.cookie.as_str());
        let old = post_grant(app, self.chapter, cookie, Some(csrf), ORIGIN, "{}").await;
        assert_eq!(decode(old).await["version_id"], self.version.to_string());
        let (one, two) = tokio::join!(
            self.submit(app, &self.cookie, tokens, ORIGIN, offered),
            self.submit(app, &self.cookie, tokens, ORIGIN, offered)
        );
        let (ok, stale) = if one.status() == StatusCode::SEE_OTHER {
            (one, two)
        } else {
            (two, one)
        };
        assert_eq!(ok.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            ok.headers()[header::LOCATION],
            format!(
                "/read/paid/{}?purchase_id={}",
                self.chapter, self.purchase_id
            )
        );
        assert_eq!(stale.status(), StatusCode::CONFLICT);
        assert!(html_body(stale).await.contains("Глава не обновлена"));
        let updated_list = private_get(app, "/me/purchases", Some(&self.cookie)).await;
        let refreshed = html_body(updated_list).await;
        assert!(refreshed.contains("Редакция 2"));
        assert!(!refreshed.contains("/me/purchases/upgrade"));
        let grant = post_grant(app, self.chapter, cookie, Some(csrf), ORIGIN, "{}").await;
        assert_eq!(grant.status(), StatusCode::OK);
        assert_eq!(decode(grant).await["version_id"], offered.to_string());
        assert_retry_preserves_evidence(url, self.buyer, self.purchase_id, &self.original);
        let facts = pg(url, &format!(
            "SELECT count(*),min(version_id) FROM chapter_purchase_facts WHERE user_id={} AND chapter_id={}",
            self.buyer, self.chapter
        ));
        assert_eq!(facts, format!("1|{}", self.version));
    }
}
