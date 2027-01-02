//! Exercise the embedded administrative Books and Sessions tabs on real PostgreSQL.
use super::*;
use tor_accounts::domain::access_audit::{LoginAuditContext, LoginEventKind, UserAgentFamily};

pub(super) async fn verify(
    app: &Router,
    lookup: &PgAccounts,
    url: &str,
    admin: i64,
    admin_digest: &[u8; 32],
    admin_cookies: &str,
    csrf: &str,
) {
    let first_token = generate_session_token();
    let first_digest = session_token_digest(&first_token);
    let second_token = generate_session_token();
    let second_digest = session_token_digest(&second_token);
    let hash = hash_password("AccountTabsFixture2027!").unwrap();
    let target = lookup
        .register_with_session(
            &format!("account-tabs-{admin}@example.test"),
            "Account tabs fixture",
            &hash,
            &first_digest,
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    assert!(lookup
        .insert_verified_session(
            target,
            &hash,
            &second_digest,
            NonZeroU32::new(3600).unwrap(),
            LoginAuditContext {
                verified_ip: None,
                agent_family: UserAgentFamily::Firefox,
                event_kind: LoginEventKind::PasswordLogin,
            },
        )
        .await
        .unwrap());
    let sql = |statement: &str| book_creation_fixture::sql(url, statement);
    sql(&format!(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level,owner_user_id)
         SELECT 'ci:admin-tabs:{target}:'||i,'ru','<script>Owned '||i||'</script>','draft','basic',{target}
         FROM generate_series(1,21) i"
    ));
    let foreign = sql(&format!(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level,owner_user_id)
         VALUES('ci:admin-tabs:foreign:{target}','ru','Foreign account tab','draft','basic',{admin})
         RETURNING id"
    ));
    let book_path = format!("/odmen/users?user_id={target}&tab=books");
    let response = send(app, request("GET", &book_path, "", admin_cookies, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = body_of(response).await;
    assert_eq!(html.matches("data-owned-book-id=").count(), 20);
    assert!(html.contains("&lt;script&gt;Owned "));
    assert!(!html.contains("<script>Owned "));
    assert!(!html.contains(&format!(r#"data-owned-book-id="{foreign}""#)));
    let first = lookup
        .administrator_owned_books(admin_digest, target, None, None)
        .await
        .unwrap();
    assert_eq!(first.rows.len(), 20);
    assert!(first.has_next && !first.has_previous);
    let last = first.rows.last().unwrap().id;
    let next = format!("{book_path}&book_before={last}");
    let response = send(app, request("GET", &next, "", admin_cookies, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        body_of(response)
            .await
            .matches("data-owned-book-id=")
            .count(),
        1
    );
    let next = lookup
        .administrator_owned_books(admin_digest, target, Some(last), None)
        .await
        .unwrap();
    assert!(next.has_previous && !next.has_next);
    let previous = lookup
        .administrator_owned_books(admin_digest, target, None, Some(next.rows[0].id))
        .await
        .unwrap();
    assert_eq!(previous.rows[0].id, first.rows[0].id);
    assert_eq!(previous.rows.len(), 20);

    let own_cookie = format!("tor-dev-session={first_token}");
    let response = send(app, request("GET", &book_path, "", &own_cookie, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let sessions_path = format!("/odmen/users?q=fixture&size=50&user_id={target}&tab=sessions");
    let response = send(
        app,
        request("GET", &sessions_path, "", admin_cookies, ORIGIN),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = body_of(response).await;
    assert!(html.contains("Вход (МСК)"));
    assert!(html.contains("firefox"));
    assert!(html.contains("Завершить все сеансы"));
    assert!(html.contains("name=\"current_password\""));
    assert!(!html.contains(&first_token));
    assert!(!html.contains(&second_token));
    let overview = lookup
        .administrator_session_overview(admin_digest, target)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(overview.sessions.len(), 2);
    let selected = overview
        .sessions
        .iter()
        .find(|session| session.browser_family == "firefox")
        .unwrap();
    let action = sessions_path.replacen("/odmen/users", "/odmen/security/sessions", 1);
    let form = format!(
        "user_id={target}&session_id={}&current_password=CreationPermissionFixture2026&csrf_token={csrf}",
        selected.id
    );
    let wrong = action.replace(&format!("user_id={target}"), &format!("user_id={admin}"));
    let response = send(app, request("POST", &wrong, &form, admin_cookies, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        lookup.active_session_user(&second_digest).await.unwrap(),
        Some(target)
    );

    let response = send(app, request("POST", &action, &form, admin_cookies, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        response.headers()[header::LOCATION].to_str().unwrap(),
        sessions_path
    );
    assert!(lookup
        .active_session_user(&second_digest)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        lookup.active_session_user(&first_digest).await.unwrap(),
        Some(target)
    );

    let form = format!(
        "user_id={target}&session_id=all&current_password=CreationPermissionFixture2026&csrf_token={csrf}"
    );
    let response = send(app, request("POST", &action, &form, admin_cookies, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert!(lookup
        .active_session_user(&first_digest)
        .await
        .unwrap()
        .is_none());
    let response = send(
        app,
        request("GET", &sessions_path, "", admin_cookies, ORIGIN),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(body_of(response).await.contains("Действующих сеансов нет"));
    assert_eq!(
        sql(&format!(
            "SELECT count(*) FROM account_admin_session_revocation_events
             WHERE administrator_user_id={admin} AND target_user_id={target}"
        )),
        "2"
    );
    let history_path = format!("/odmen/users?user_id={target}&tab=history");
    let response = send(app, request("GET", &history_path, "", admin_cookies, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let history = body_of(response).await;
    assert!(history.contains("Завершён сеанс"));
    assert!(history.contains("Завершены сеансы"));
    assert!(!history.contains(&selected.id));
    assert!(!history.contains(&first_token));
    assert!(!history.contains(&second_token));

    // Synthetic role events are isolated to the disposable test account;
    // exercise deterministic keyset ordering and equal timestamps.
    sql(&format!(
        "INSERT INTO account_role_events(user_id,role,value,changed_by)
         SELECT {target},'author','granted',{admin} FROM generate_series(1,31)"
    ));
    let first = lookup
        .administrator_account_history(admin_digest, target, None)
        .await
        .unwrap();
    assert_eq!(first.rows.len(), 30);
    let cursor = first.next.unwrap();
    let next = lookup
        .administrator_account_history(admin_digest, target, Some(cursor))
        .await
        .unwrap();
    assert_eq!(next.rows.len(), 3);
    assert!(next.next.is_none());
    assert!(first.rows.iter().all(|row| !next.rows.iter().any(|other|
        (row.kind, row.id) == (other.kind, other.id))));
    let next_path = format!(
        "{history_path}&history_before={}.{}.{}", cursor.micros, cursor.kind, cursor.id
    );
    let response = send(app, request("GET", &next_path, "", admin_cookies, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(body_of(response).await.matches("data-account-event=").count(), 3);

}
