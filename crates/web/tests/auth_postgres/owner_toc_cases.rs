//! BOOK-04: isolated shared owner TOC acceptance.
use super::*;

#[path = "owner_toc_cases/roles.rs"]
mod roles;
#[path = "owner_toc_cases/scale.rs"]
mod scale;
#[path = "owner_toc_cases/withdrawal_preview.rs"]
mod withdrawal_preview;

/// BOOK-04: real owner metadata on the same book URL, never in the guest
/// TOC, a revoked session, or the owner's explicit reader view.
pub(super) async fn verify_shared_owner_toc(
    app: &Router,
    accounts: &PgAccounts,
    book: i64,
    session: &str,
    revoked: &str,
) {
    use tor_accounts::services::security::generate_session_token;
    use tor_books::{
        repositories::postgres::PgAuthoring,
        services::authoring::{save_chapter, SaveChapterRequest},
    };
    let actor: i64 = fixture_sql(&format!("SELECT owner_user_id FROM books WHERE id={book}"))
        .parse()
        .unwrap();
    let author = PgAuthoring::new(accounts.pool().clone());
    let start = author.next_owned_chapter_number(actor, book).await.unwrap();
    let mut saved = Vec::new();
    for (number, title) in [
        (start, "OWNER_TOC_DRAFT"),
        (start + 1, "OWNER_TOC_SCHEDULE"),
    ] {
        let command = save_chapter(SaveChapterRequest {
            book_id: book as u64,
            chapter_id: None,
            number,
            expected_revision: 0,
            title,
            body: "OWNER_TOC_PRIVATE_BODY",
            access: "free",
            price_amount: 0,
            command_key: &generate_session_token(),
        })
        .unwrap();
        saved.push(
            author
                .create_pending_free_chapter(actor, &command)
                .await
                .unwrap(),
        );
    }
    let utc = fixture_sql(
        "SELECT to_char((now()+interval '1 day') AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI')",
    );
    author
        .schedule_pending_free_chapter(
            actor,
            book,
            saved[1].chapter_id,
            saved[1].revision,
            saved[1].version_id,
            &utc,
        )
        .await
        .unwrap();
    let path = format!("/books/{book}");
    for cookies in ["", revoked] {
        let response = send(app, request("GET", &path, "", cookies, ORIGIN)).await;
        assert_eq!(response.status(), StatusCode::OK);
        let html = body_of(response).await;
        assert!(!html.contains("OWNER_TOC_"));
        assert!(!html.contains("Управление главами"));
        assert!(!html.contains("Действия с группой глав"));
        assert!(!html.contains("owner-toc-selection"));
        assert!(!html.contains("<!--BOOK_TOC_ITEMS_"));
    }
    let response = send(app, request("GET", &path, "", session, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let html = body_of(response).await;
    assert!(html.contains("OWNER_TOC_DRAFT"));
    assert!(html.contains("OWNER_TOC_SCHEDULE"));
    assert!(html.contains("Черновик (не виден читателям)"));
    assert!(html.contains("Отложена:"));
    assert!(html.contains("Управлять отложкой"));
    assert!(html.contains("Действия с группой глав"));
    assert!(html.contains("owner-toc-selection"));
    assert!(html.contains(&format!(
        "value=\"{start}\" aria-label=\"Выбрать главу {start}\""
    )));
    let next_number = start + 1;
    let selected_path = format!(
        "/me/books/{book}/settings/chapter-order?toc_chapter={next_number}&toc_chapter={start}"
    );
    let response = send(app, request("GET", &selected_path, "", session, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let selected = body_of(response).await;
    for id in ["group-numbers", "bulk-publish-numbers", "archive-numbers"] {
        assert!(selected.contains(&format!(
            "id=\"{id}\" class=\"ui-input\" value=\"{start}, {next_number}\""
        )));
    }
    assert!(!selected.contains("OWNER_TOC_PRIVATE_BODY"));
    let invalid = format!("/me/books/{book}/settings/chapter-order?toc_chapter=0");
    let response = send(app, request("GET", &invalid, "", session, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(html.contains(&format!("/me/books/{book}/settings/chapter-order")));
    assert!(html.contains(&format!(
        "/me/books/{book}/chapters/{}/edit",
        saved[0].chapter_id
    )));
    assert!(html.contains(&format!("/me/books/{book}/settings")));
    assert!(!html.contains("OWNER_TOC_PRIVATE_BODY"));
    for chapter in &saved {
        assert!(!html.contains(&format!("href=\"/reader/{}\"", chapter.chapter_id)));
    }
    let preview = send(
        app,
        request("GET", &format!("{path}?view=reader"), "", session, ORIGIN),
    )
    .await;
    assert_eq!(preview.status(), StatusCode::OK);
    let preview = body_of(preview).await;
    assert!(!preview.contains("OWNER_TOC_"));
    assert!(!preview.contains("Управлять отложкой"));
    assert!(!preview.contains("Действия с группой глав"));
    assert!(!preview.contains("owner-toc-selection"));
    assert!(preview.contains("Вернуться к управлению главами"));
    let next = format!("{path}?limit=1&after={}.{}", start, saved[0].chapter_id);
    let next = send(app, request("GET", &next, "", session, ORIGIN)).await;
    assert_eq!(next.status(), StatusCode::OK);
    let next = body_of(next).await;
    assert!(!next.contains("OWNER_TOC_DRAFT"));
    assert!(next.contains("OWNER_TOC_SCHEDULE"));
    roles::verify_owner_only_group_surface(app, accounts, book, actor, start, saved[0].chapter_id)
        .await;
    withdrawal_preview::verify_preview(app, book, session, revoked, start).await;
    verify_public_display_order(app, book, session, revoked).await;
    scale::verify_book_pages(
        app,
        book,
        session,
        revoked,
        next_number,
        saved[1].chapter_id,
    )
    .await;
}

async fn verify_public_display_order(app: &Router, book: i64, session: &str, revoked: &str) {
    let ids = fixture_sql(&format!(
        "SELECT c.id,c.chapter_no FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id
         WHERE c.book_id={book} AND c.access_level='free' AND c.visibility='public'
           AND NOT c.admin_hold AND NOT c.is_deleted
           AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
         ORDER BY c.chapter_no LIMIT 2"
    ));
    let ids: Vec<(&str, &str)> = ids
        .lines()
        .map(|line| line.split_once('|').unwrap())
        .collect();
    let [(first, first_no), (second, second_no)] = ids.as_slice() else {
        panic!("at least two visible free chapters are required");
    };
    let page = format!("/books/{book}?limit=1");
    let first_page = send(app, request("GET", &page, "", session, ORIGIN)).await;
    assert_eq!(first_page.status(), StatusCode::OK);
    let first_page = body_of(first_page).await;
    let marker = format!("href=\"{page}&amp;after=");
    let old_page = first_page
        .split_once(&marker)
        .unwrap()
        .1
        .split_once("#chapters\"")
        .unwrap()
        .0;
    let old_page = format!("{page}&after={old_page}");

    let base = format!("/api/v1/books/{book}/toc/window");
    let around = format!("{base}?limit=1&around_chapter_id={first}");
    let response = send(app, request("GET", &around, "", "", ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let initial: serde_json::Value = serde_json::from_str(&body_of(response).await).unwrap();
    let stale = initial["after_cursor"].as_str().expect("legacy cursor");
    assert!(!stale.contains(':'));

    let settings = format!("/me/books/{book}/settings/chapter-order");
    let anonymous = send(app, request("GET", &settings, "", "", ORIGIN)).await;
    assert_eq!(anonymous.status(), StatusCode::SEE_OTHER);
    let response = send(app, request("GET", &settings, "", session, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let csrf_cookie = cookie(&response, "tor-dev-csrf=");
    let form = body_of(response).await;
    for section in [
        "chapter-order",
        "bulk-free-publish",
        "bulk-free-schedule",
        "bulk-schedule-change",
        "bulk-draft-archive",
    ] {
        assert!(form.contains(&format!("href=\"#{section}\"")));
        assert!(form.contains(&format!("id=\"{section}\"")));
    }
    let csrf = csrf_token(&form);
    let cookies = format!("{session}; {csrf_cookie}");
    let form =
        format!("action=preview&chapter_no={second_no}&before_no={first_no}&csrf_token={csrf}");
    let response = send(
        app,
        request("POST", &settings, &form, &cookies, "http://127.0.0.1:9999"),
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let expired = format!("{revoked}; {csrf_cookie}");
    let response = send(app, request("POST", &settings, &form, &expired, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = send(app, request("POST", &settings, &form, &cookies, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let confirmation = body_of(response).await;
    assert!(confirmation.contains("Подтвердить перестановку"));
    let still_original = send(app, request("GET", &around, "", "", ORIGIN)).await;
    let still_original: serde_json::Value =
        serde_json::from_str(&body_of(still_original).await).unwrap();
    assert_eq!(still_original["after_cursor"].as_str(), Some(stale));
    let hidden = |name| {
        let marker = format!("name=\"{name}\" value=\"");
        confirmation
            .split_once(&marker)
            .unwrap()
            .1
            .split_once('"')
            .unwrap()
            .0
    };
    let apply = format!(
        "action=apply&chapter_id={}&before_id={}&revision={}&current_key={}&next_key={}&csrf_token={csrf}",
        hidden("chapter_id"),
        hidden("before_id"),
        hidden("revision"),
        hidden("current_key"),
        hidden("next_key"),
    );
    let response = send(app, request("POST", &settings, &apply, &cookies, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let stale_html = send(app, request("GET", &old_page, "", session, ORIGIN)).await;
    assert_eq!(stale_html.status(), StatusCode::SEE_OTHER);
    assert_eq!(stale_html.headers()[header::CACHE_CONTROL], "no-store");
    let current = stale_html.headers()[header::LOCATION].to_str().unwrap();
    assert_eq!(current, format!("{page}#chapters"));
    let current_url = current.split_once('#').unwrap().0;
    let recovered = send(app, request("GET", current_url, "", session, ORIGIN)).await;
    assert_eq!(recovered.status(), StatusCode::OK);
    let recovered = body_of(recovered).await;
    assert!(recovered.contains("owner-toc-selection"));
    assert!(recovered.contains(&format!("href=\"/reader/{second}\"")));

    let replay = send(app, request("POST", &settings, &apply, &cookies, ORIGIN)).await;
    assert_eq!(replay.status(), StatusCode::CONFLICT);
    let response = send(
        app,
        request(
            "GET",
            &format!("{base}?limit=1&after={stale}"),
            "",
            "",
            ORIGIN,
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let response = send(
        app,
        request(
            "GET",
            &format!("{base}?limit=1&around_chapter_id={second}"),
            "",
            "",
            ORIGIN,
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let page: serde_json::Value = serde_json::from_str(&body_of(response).await).unwrap();
    assert_eq!(page["items"][0]["chapter_id"].as_str(), Some(*second));
    let cursor = page["after_cursor"]
        .as_str()
        .expect("current revision cursor");
    assert!(cursor.starts_with("1:"));
    let response = send(
        app,
        request(
            "GET",
            &format!("{base}?limit=1&after={cursor}"),
            "",
            "",
            ORIGIN,
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let next: serde_json::Value = serde_json::from_str(&body_of(response).await).unwrap();
    assert_eq!(next["items"][0]["chapter_id"].as_str(), Some(*first));

    let response = send(
        app,
        request("GET", &format!("/books/{book}"), "", "", ORIGIN),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = body_of(response).await;
    let first_link = html.find(&format!("href=\"/reader/{first}\"")).unwrap();
    let second_link = html.find(&format!("href=\"/reader/{second}\"")).unwrap();
    assert!(second_link < first_link);

    verify_group_and_undo(app, book, session, &cookies, csrf, [first_no, second_no]).await;
}

async fn verify_group_and_undo(
    app: &Router,
    book: i64,
    session: &str,
    cookies: &str,
    csrf: &str,
    numbers: [&str; 2],
) {
    let path = format!("/me/books/{book}/settings/chapter-order");
    let ordered = || {
        fixture_sql(&format!(
            "SELECT chapter_no FROM chapters WHERE book_id={book}
             ORDER BY COALESCE(display_order_key,chapter_no::BIGINT * 4294967296),id"
        ))
    };
    let original = ordered();
    let preview = format!(
        "action=group_preview&group_numbers={}%2C{}&before_no=&csrf_token={csrf}",
        numbers[0], numbers[1]
    );
    let response = send(app, request("POST", &path, &preview, cookies, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = body_of(response).await;
    assert!(html.contains("Подтвердить перемещение группы"));
    assert!(html.contains("Выбрано глав: 2"));
    assert_eq!(ordered(), original);
    let confirm = reviewed_group_form(&html, "group_apply", csrf);
    let invalid = format!("{confirm}&group_numbers=1");
    assert_eq!(
        send(app, request("POST", &path, &invalid, cookies, ORIGIN))
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(app, request("POST", &path, &confirm, cookies, ORIGIN))
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    assert_ne!(ordered(), original);
    assert_eq!(
        send(app, request("POST", &path, &confirm, cookies, ORIGIN))
            .await
            .status(),
        StatusCode::CONFLICT
    );
    let undo = format!("action=undo_preview&csrf_token={csrf}");
    let response = send(app, request("POST", &path, &undo, cookies, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = body_of(response).await;
    assert!(html.contains("Подтвердить отмену перестановки"));
    let confirm = reviewed_group_form(&html, "undo_apply", csrf);
    assert_eq!(
        send(app, request("POST", &path, &confirm, cookies, ORIGIN))
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(ordered(), original);
    assert_eq!(
        send(app, request("POST", &path, &undo, cookies, ORIGIN))
            .await
            .status(),
        StatusCode::CONFLICT
    );
    let form = send(app, request("GET", &path, "", session, ORIGIN)).await;
    assert_eq!(form.status(), StatusCode::OK);
    let html = body_of(form).await;
    assert!(html.contains("Последние изменения порядка"));
    assert!(html.contains("Изменение №3: отмена изменения №2. Глав: 2."));
    assert!(html.contains("Изменение №2: перенос. Глав: 2."));
    assert!(!html.contains("PRIVATE S058 browser content"));
}

fn reviewed_group_form(html: &str, action: &str, csrf: &str) -> String {
    let hidden = |name| {
        let marker = format!("name=\"{name}\" value=\"");
        html.split_once(&marker)
            .unwrap()
            .1
            .split_once('"')
            .unwrap()
            .0
    };
    let encoded = hidden("group_plan").replace(',', "%2C").replace(';', "%3B");
    format!(
        "action={action}&revision={}&group_plan={encoded}&csrf_token={csrf}",
        hidden("revision")
    )
}

fn fixture_sql(sql: &str) -> String {
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated PostgreSQL test URL");
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("/tor_ci"));
    let output = std::process::Command::new("psql")
        .args([
            "-X",
            "-A",
            "-t",
            "-q",
            "-v",
            "ON_ERROR_STOP=1",
            "--dbname",
            &url,
            "--command",
            sql,
        ])
        .output()
        .expect("psql installed on disposable CI");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}
