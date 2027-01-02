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
    let home = send(app, request("GET", "/me", "", session, ORIGIN)).await;
    assert_eq!(home.status(), StatusCode::OK);
    let home = body_of(home).await;
    assert!(home.contains("data-work-metric=\"moderation\""));
    assert!(home.contains("href=\"/me/books?status=moderation&amp;refresh=1\""));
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
    assert!(html.contains(&format!("href=\"/books/{joined}\"")));
    let translator_token = snapshot(&html).to_owned();
    assert_ne!(translator_token, token);

    let chapter: i64 = fixture_sql(&format!(
        "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
         VALUES({joined},1,'Participant private chapter','draft','free',0) RETURNING id"
    )).parse().unwrap();
    fixture_sql(&format!(
        "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
         VALUES({chapter},1,'PARTICIPANT_PRIVATE_BODY_SENTINEL')"
    ));
    fixture_sql(&format!(
        "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount,admin_hold)
         VALUES({joined},2,'HELD_CHAPTER_TITLE_SENTINEL','draft','free',0,true)"
    ));
    let canonical = format!("/books/{joined}");
    assert_closed_participant(app, session, &canonical, joined).await;
    assert_participant_issues(app, session, joined).await;
    for (path, cookie) in [
        (canonical.clone(), ""),
        (format!("{canonical}?view=reader"), session),
    ] {
        let response = send(app, request("GET", &path, "", cookie, ORIGIN)).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert!(!body_of(response).await.contains("Participant private chapter"));
    }
    for path in [
        format!("/me/books/{joined}/settings"),
        format!("/me/books/{joined}/chapters/new"),
        format!("/me/books/{joined}/chapters/import"),
        format!("/me/books/{joined}/chapters/{chapter}/edit"),
    ] {
        let response = send(app, request("GET", &path, "", session, ORIGIN)).await;
        assert!(matches!(response.status(), StatusCode::NOT_FOUND | StatusCode::FORBIDDEN), "{path}");
        assert!(!body_of(response).await.contains("PARTICIPANT_PRIVATE_BODY_SENTINEL"));
    }
    fixture_sql(&format!("UPDATE books SET admin_hold=true WHERE id={joined}"));
    assert_eq!(
        send(app, request("GET", &canonical, "", session, ORIGIN)).await.status(),
        StatusCode::NOT_FOUND
    );
    fixture_sql(&format!("UPDATE books SET admin_hold=false WHERE id={joined}"));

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
    assert_closed_participant(app, session, &canonical, joined).await;
    assert_participant_issues(app, session, joined).await;
    fixture_sql(&format!(
        "UPDATE book_members SET is_active=false
         WHERE book_id={joined} AND user_id={actor}"
    ));
    let stale = format!("/me/books?snapshot={moderator_token}&page=1");
    assert_eq!(
        send(app, request("GET", &stale, "", session, ORIGIN)).await.status(),
        StatusCode::CONFLICT
    );
    let response = send(app, request("GET", &canonical, "", session, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert!(!body_of(response).await.contains("Participant private chapter"));
    let issues = format!("/me/books/{joined}/issues");
    assert_eq!(
        send(app, request("GET", &issues, "", session, ORIGIN))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    println!("H_WORKSPACE_ROLE_FILTER_BULK_SUBSET_REVOCATION_OK");
}

async fn assert_closed_participant(app: &Router, session: &str, path: &str, book: i64) {
    let response = send(app, request("GET", path, "", session, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(response.headers()["x-robots-tag"], "noindex, nofollow");
    let html = body_of(response).await;
    assert!(html.contains("book-detail-v14"));
    assert!(html.contains("Participant private chapter"));
    assert!(html.contains(&format!("/books/{book}/stats")));
    for forbidden in [
        "HELD_CHAPTER_TITLE_SENTINEL", "PARTICIPANT_PRIVATE_BODY_SENTINEL",
        "/read/paid/", "owner-toc-selection", "book-hero-actions__follow",
    ] {
        assert!(!html.contains(forbidden), "{forbidden}");
    }
    assert!(html.contains(&format!("href=\"/me/books/{book}/issues\"")));
    for forbidden in ["settings", "chapters/", "registration-status", "cover/"] {
        assert!(!html.contains(&format!("/me/books/{book}/{forbidden}")));
    }
}

async fn assert_participant_issues(app: &Router, session: &str, book: i64) {
    let path = format!("/me/books/{book}/issues");
    let response = send(app, request("GET", &path, "", session, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let html = body_of(response).await;
    assert!(html.contains("Ошибки текста"));
    assert!(html.contains(&format!("href=\"/books/{book}\"")));
    assert!(!html.contains(&format!("/me/books/{book}/chapters/")));
}
