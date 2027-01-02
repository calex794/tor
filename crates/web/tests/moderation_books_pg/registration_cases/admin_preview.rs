//! Verify the ordinary Book URL with real session and registration state.
use super::*;

pub(super) async fn verify(
    app: &Router,
    accounts: &PgAccounts,
    url: &str,
    nonce: u128,
    book: i64,
    admin: i64,
    admin_cookie: &str,
) {
    let path = format!("/books/{book}");
    let guest = request(app, "GET", &path, "", ORIGIN, "").await;
    assert_eq!(guest.status(), StatusCode::NOT_FOUND);
    let response = request(app, "GET", &path, admin_cookie, ORIGIN, "").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(response.headers()["x-robots-tag"], "noindex, nofollow");
    let page = html(response).await;
    assert!(page.contains("book-detail-v14"));
    assert!(page.contains("Административный просмотр"));
    assert!(page.contains("&lt;script&gt;Await review&lt;/script&gt;"));
    assert!(page.contains("Ожидает модерации"));
    assert!(!page.contains("<script>Await review</script>"));
    assert!(!page.contains(&format!("/me/books/{book}/")));
    assert!(!page.contains("book-hero-actions__follow"));
    assert!(!page.contains("chapter-toc"));
    assert!(!page.contains("staging/covers/"));
    let reader = format!("{path}?view=reader");
    assert_eq!(
        request(app, "GET", &reader, admin_cookie, ORIGIN, "")
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let token = generate_session_token();
    let digest = session_token_digest(&token);
    let outsider = accounts
        .register_with_session(
            &format!("mod-reg-preview-outsider-{nonce}@example.invalid"),
            "Preview outsider",
            &hash_password("ModPreviewOutside2026!").unwrap(),
            &digest,
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let cookie = format!("tor-dev-session={token}");
    assert_eq!(
        request(app, "GET", &path, &cookie, ORIGIN, "")
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert!(
        accounts
            .administrative_book_preview(&digest, book)
            .await
            .unwrap()
            .is_none()
    );
    pg(
        url,
        &format!(
            "INSERT INTO account_roles(user_id,role,is_active) VALUES({outsider},'moderator',true)"
        ),
    );
    assert_eq!(
        request(app, "GET", &path, &cookie, ORIGIN, "")
            .await
            .status(),
        StatusCode::NOT_FOUND
    );

    // A prior successful request does not confer continuing administrative access.
    pg(
        url,
        &format!(
            "UPDATE account_roles SET is_active=false
             WHERE user_id={admin} AND role='administrator'"
        ),
    );
    let revoked = request(app, "GET", &path, admin_cookie, ORIGIN, "").await;
    assert_eq!(revoked.status(), StatusCode::NOT_FOUND);
    pg(
        url,
        &format!(
            "UPDATE account_roles SET is_active=true
             WHERE user_id={admin} AND role='administrator'"
        ),
    );
    assert_eq!(
        request(app, "GET", &path, admin_cookie, ORIGIN, "")
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT visibility||':'||visibility_status||':'||admin_hold::text
                 FROM books WHERE id={book}"
            ),
        ),
        "draft:pending_moderation:false"
    );
    assert_eq!(
        pg(
            url,
            &format!("SELECT count(*) FROM book_registration_decisions WHERE book_id={book}"),
        ),
        "0"
    );
}
