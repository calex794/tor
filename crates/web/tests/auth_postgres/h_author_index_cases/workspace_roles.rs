//! Actor-scoped mixed workspace, role filters and owner-only bulk tokens.
use super::*;
use super::super::b06_cases::fixture_sql;

fn snapshot(html: &str) -> &str {
    html.split("data-snapshot=\"").nth(1).unwrap().split('"').next().unwrap()
}

pub(super) async fn mixed_workspace(
    app: &Router,
    session: &str,
    actor: i64,
    seed: i64,
) {
    let foreign_owner: i64 = fixture_sql(&format!(
        "SELECT id FROM users WHERE id<>{actor} AND account_state='active'
         ORDER BY id LIMIT 1"
    ))
    .parse()
    .unwrap();
    let prefix = format!("Workspace role fixture {seed}");
    let create = |suffix: &str, owner: i64| -> i64 {
        fixture_sql(&format!(
            "INSERT INTO books
               (source_identity,target_language,title,visibility,visibility_status,
                registration_requires_review,owner_user_id,access_level)
             VALUES ('ci:workspace-role:{seed}:{suffix}','ru','{prefix} {suffix}',
                     'draft','pending_moderation',true,{owner},'basic') RETURNING id"
        )).parse().unwrap()
    };
    let own = create("own", actor);
    let joined = create("joined", foreign_owner);
    fixture_sql(&format!(
        "INSERT INTO book_members(book_id,user_id,role,is_active)
         VALUES ({own},{actor},'owner',true),({joined},{foreign_owner},'owner',true),
                ({joined},{actor},'translator',true) ON CONFLICT DO NOTHING"
    ));
    let query = format!("/me/books?q=Workspace+role+fixture+{seed}");
    let response = send(app, request("GET", &query, "", session, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let csrf_cookie = cookie(&response, "tor-dev-csrf=");
    let html = body_of(response).await;
    assert!(html.contains("Найдено: 2"));
    assert!(html.contains("name=\"role\""));
    assert!(html.contains("Переводчик"));
    assert!(html.contains("Создатель"));
    assert!(html.contains("data-total=\"1\""));
    assert!(html.contains(&format!("data-owner-select-id=\"{own}\"")));
    assert!(!html.contains(&format!("data-owner-select-id=\"{joined}\"")));
    let token = snapshot(&html);
    let csrf = csrf_token(&html);
    let form = format!(
        "action=preview&snapshot={token}&mode=explicit&ids={joined}&enabled=1&csrf_token={csrf}"
    );
    let cookies = format!("{session}; {csrf_cookie}");
    let denied = send(
        app,
        request("POST", "/me/books/bulk-schedule", &form, &cookies, ORIGIN),
    ).await;
    assert_eq!(denied.status(), StatusCode::BAD_REQUEST);

    let translator_path = format!("{query}&role=translator&sort=income");
    let response = send(app, request("GET", &translator_path, "", session, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = body_of(response).await;
    assert!(html.contains("Найдено: 1"));
    assert!(html.contains("value=\"translator\" selected"));
    assert!(html.contains(&format!("{prefix} joined")));
    assert!(!html.contains(&format!("{prefix} own")));
    assert!(!html.contains("data-owner-selection-bar"));
    assert!(!html.contains("owner-book-income"));
    assert!(!html.contains(&format!("/me/books/{joined}/settings")));
    assert!(!html.contains(&format!("/me/books/{joined}/chapters/new")));
    assert!(html.contains(&format!("/books/{joined}/stats")));
    let translator_token = snapshot(&html).to_owned();
    assert_ne!(translator_token, token);

    let invalid = format!("{query}&role=team_owner");
    assert_eq!(
        send(app, request("GET", &invalid, "", session, ORIGIN)).await.status(),
        StatusCode::BAD_REQUEST
    );
    fixture_sql(&format!(
        "UPDATE book_members SET role='moderator'
         WHERE book_id={joined} AND user_id={actor}"
    ));
    let stale = format!("/me/books?snapshot={translator_token}&page=1");
    assert_eq!(
        send(app, request("GET", &stale, "", session, ORIGIN)).await.status(),
        StatusCode::CONFLICT
    );
    let moderator_path = format!("{query}&role=moderator");
    let response = send(app, request("GET", &moderator_path, "", session, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = body_of(response).await;
    assert!(html.contains("Найдено: 1"));
    assert!(html.contains("value=\"moderator\" selected"));
    let moderator_token = snapshot(&html).to_owned();
    fixture_sql(&format!(
        "UPDATE book_members SET is_active=false
         WHERE book_id={joined} AND user_id={actor}"
    ));
    let stale = format!("/me/books?snapshot={moderator_token}&page=1");
    assert_eq!(
        send(app, request("GET", &stale, "", session, ORIGIN)).await.status(),
        StatusCode::CONFLICT
    );
    println!("H_WORKSPACE_ROLE_FILTER_BULK_SUBSET_REVOCATION_OK");
}
