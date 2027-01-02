//! Admin-only control registry and return-state checks against PostgreSQL.
use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) async fn registry(
    app: &Router,
    accounts: &PgAccounts,
    url: &str,
    nonce: u128,
    fresh: i64,
    book_owner: i64,
    admin_token: &str,
    moderator_token: &str,
    admin_cookie: &str,
) {
    use tor_accounts::repositories::{
        moderation_books::ModerationBooksError, moderation_control::ControlFilters,
    };
    let filters = ControlFilters {
        before: None,
        after: None,
        search: None,
        status: Some("pending_moderation"),
        hold: Some(false),
        level: None,
        oldest_first: false,
        size: 20,
    };
    let owner_search = book_owner.to_string();
    let filters = ControlFilters {
        search: Some(&owner_search),
        ..filters
    };
    let page = accounts
        .administrator_book_control(&session_token_digest(admin_token), filters)
        .await
        .unwrap();
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].id, fresh);
    assert_eq!(page.rows[0].owner_name.as_deref(), Some("Outsider"));
    assert!(matches!(
        accounts
            .administrator_book_control(&session_token_digest(moderator_token), filters)
            .await,
        Err(ModerationBooksError::Denied)
    ));
    assert!(matches!(
        accounts
            .administrator_book_control(
                &session_token_digest(admin_token),
                ControlFilters {
                    size: 101,
                    ..filters
                },
            )
            .await,
        Err(ModerationBooksError::Invalid)
    ));
    let filtered = format!(
        "/moderation/books/control?q={book_owner}&status=pending_moderation&hold=no&size=20"
    );
    let page = request(app, "GET", &filtered, admin_cookie, ORIGIN, "").await;
    assert_eq!(page.status(), StatusCode::OK);
    let body = html(page).await;
    assert!(body.contains("admin-control-card"));
    assert!(body.contains(&format!("Outsider (#{book_owner})")));
    assert!(body.contains("Статус регистрации меняется"));
    assert!(!body.contains(&format!("/moderation/books/{fresh}/visibility")));
    assert!(!body.contains(&format!("href=\"/books/{fresh}\"")));
    assert!(!body.contains("private moderation title"));

    let prefix = format!("control-pagination-{nonce}");
    pg(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,access_level)
             SELECT 'ci:{prefix}:'||i,'ru','{prefix}-'||i,'draft','basic'
             FROM generate_series(1,21) i"
        ),
    );
    let filter = ControlFilters {
        search: Some(&prefix),
        status: None,
        ..filters
    };
    let session = session_token_digest(&admin_token);
    let first = accounts
        .administrator_book_control(&session, filter)
        .await
        .unwrap();
    assert_eq!(first.rows.len(), 20);
    assert!(first.has_next && !first.has_previous);
    assert!(first.rows.windows(2).all(|pair| pair[0].id > pair[1].id));
    let next = accounts
        .administrator_book_control(
            &session,
            ControlFilters {
                before: Some(first.rows.last().unwrap().id),
                ..filter
            },
        )
        .await
        .unwrap();
    assert_eq!(next.rows.len(), 1);
    assert!(!next.has_next && next.has_previous);
    let previous = accounts
        .administrator_book_control(
            &session,
            ControlFilters {
                after: Some(next.rows[0].id),
                ..filter
            },
        )
        .await
        .unwrap();
    assert_eq!(previous.rows[0].id, first.rows[0].id);
    assert_eq!(previous.rows.len(), 20);
    let oldest = accounts
        .administrator_book_control(
            &session,
            ControlFilters {
                oldest_first: true,
                ..filter
            },
        )
        .await
        .unwrap();
    assert_eq!(oldest.rows[0].id, next.rows[0].id);
}

pub(super) async fn restriction_and_return(
    app: &Router,
    url: &str,
    book: i64,
    admin_cookie: &str,
    csrf: &str,
) {
    // At this point the fixture book is blocked, but its hold has been lifted.
    let action =
        format!("/moderation/books/{book}/hold?q={book}&status=blocked&sort=oldest&size=50");
    let form = format!("csrf_token={csrf}&expected_hold=false&new_hold=true");
    let missing = request(app, "POST", &action, admin_cookie, ORIGIN, &form).await;
    assert_eq!(missing.status(), StatusCode::BAD_REQUEST);
    let form = format!("{form}&reason=Audit%20%3Cscript%3Eexample%3C%2Fscript%3E");
    let response = request(app, "POST", &action, admin_cookie, ORIGIN, &form).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        response.headers()[header::LOCATION].to_str().unwrap(),
        format!("/moderation/books/control?q={book}&status=blocked&sort=oldest&size=50#control-book-{book}")
    );
    assert_eq!(
        request(app, "POST", &action, admin_cookie, ORIGIN, &form)
            .await
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        pg(
            url,
            &format!("SELECT count(*) FROM moderation_book_hold_events WHERE book_id={book} AND reason IS NOT NULL"),
        ),
        "1"
    );
    assert_eq!(
        pg(
            url,
            &format!("SELECT reason FROM moderation_book_hold_events WHERE book_id={book} AND reason IS NOT NULL"),
        ),
        "Audit <script>example</script>"
    );
    let response = request(
        app,
        "GET",
        &format!("/moderation/books/{book}/history"),
        admin_cookie,
        ORIGIN,
        "",
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = html(response).await;
    assert!(body.contains("Удержание: Установлено"));
    assert!(body.contains("Видимость: Заблокирована"));
    assert!(body.contains("Audit &lt;script&gt;example&lt;/script&gt;"));
    assert!(!body.contains("Audit <script>example</script>"));
    assert!(body.contains("Причина не зафиксирована"));
    assert!(body.contains("МСК"));

    let release = format!("csrf_token={csrf}&expected_hold=true&new_hold=false");
    assert_eq!(
        request(app, "POST", &action, admin_cookie, ORIGIN, &release)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
}
