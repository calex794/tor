//! Site registration moderation has a separate review, not visibility bypass.
use super::*;

#[tokio::test]
#[ignore = "requires isolated PostgreSQL 18 tor_ci"]
async fn initial_book_registration_requires_site_approval_and_keeps_private_reviewer() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.ends_with("/tor_ci") && url.contains("127.0.0.1"));
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool();
    let accounts = PgAccounts::from_pool(pool.clone());
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let password = hash_password("SiteModeratorApproval2026!").unwrap();
    let ttl = NonZeroU32::new(3600).unwrap();
    let admin_token = generate_session_token();
    let owner_token = generate_session_token();
    let csrf = generate_session_token();
    let admin = accounts
        .register_with_session(
            &format!("mod-reg-admin-{nonce}@example.invalid"),
            "Site Moderator",
            &password,
            &session_token_digest(&admin_token),
            ttl,
        )
        .await
        .unwrap();
    let owner = accounts
        .register_with_session(
            &format!("mod-reg-owner-{nonce}@example.invalid"),
            "Book Owner",
            &password,
            &session_token_digest(&owner_token),
            ttl,
        )
        .await
        .unwrap();
    pg(
        &url,
        &format!(
        "INSERT INTO account_roles(user_id,role,is_active) VALUES({admin},'administrator',true)"
    ),
    );
    let book: i64 = pg(
        &url,
        &format!(
            "INSERT INTO books
             (source_identity,target_language,title,visibility,visibility_status,
              registration_requires_review,owner_user_id,access_level)
             VALUES('ci:mod-reg:{nonce}','ru','<script>Await review</script>',
                    'draft','pending_moderation',true,{owner},'basic')
             RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let app = tor_web::router_with_postgres_reading_auth(
        catalog,
        PgReader::new(pool.clone()),
        accounts.clone(),
        false,
        ORIGIN.to_owned(),
    );
    let admin_cookie = format!("tor-dev-session={admin_token}; tor-dev-csrf={csrf}");
    let owner_cookie = format!("tor-dev-session={owner_token}; tor-dev-csrf={csrf}");
    let queue_path = "/moderation/books/registrations";
    let decision_path = format!("/moderation/books/{book}/registration");
    let body = format!("csrf_token={csrf}&expected_revision=1&action=approve");
    let canonical = format!("/books/{book}");
    let legacy = format!("/me/books/{book}");
    let redirect = request(&app, "GET", &legacy, &owner_cookie, ORIGIN, "").await;
    assert_eq!(redirect.status(), StatusCode::SEE_OTHER);
    assert_eq!(redirect.headers()[header::LOCATION], canonical.as_str());
    assert_eq!(redirect.headers()[header::CACHE_CONTROL], "no-store");
    let malformed = format!("{legacy}?after=bad");
    assert_eq!(
        request(&app, "GET", &malformed, &admin_cookie, ORIGIN, "")
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        request(&app, "GET", &malformed, &owner_cookie, ORIGIN, "")
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let closed = request(&app, "GET", &canonical, &owner_cookie, ORIGIN, "").await;
    assert_eq!(closed.status(), StatusCode::OK);
    assert_eq!(closed.headers()[header::CACHE_CONTROL], "no-store");
    let closed_html = html(closed).await;
    assert!(closed_html.contains("Ожидает модерации"));
    assert!(closed_html.contains("book-detail-v14"));
    assert!(closed_html.contains("noindex, nofollow"));
    assert!(!closed_html.contains("Опубликовать книгу"));
    assert!(!closed_html.contains("В библиотеку"));
    for cookie in ["", admin_cookie.as_str()] {
        assert_eq!(
            request(&app, "GET", &canonical, cookie, ORIGIN, "")
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
    }

    assert_eq!(
        request(&app, "GET", queue_path, "", ORIGIN, "")
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        request(&app, "GET", queue_path, &owner_cookie, ORIGIN, "")
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(&app, "POST", &decision_path, &owner_cookie, ORIGIN, &body)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(
            &app,
            "POST",
            &decision_path,
            &admin_cookie,
            "https://evil.invalid",
            &body
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    pg(
        &url,
        &format!(
            "INSERT INTO account_roles(user_id,role,is_active) VALUES({owner},'moderator',true)"
        ),
    );
    let own_queue = request(
        &app,
        "GET",
        &format!("{queue_path}?q={book}"),
        &owner_cookie,
        ORIGIN,
        "",
    )
    .await;
    assert_eq!(own_queue.status(), StatusCode::OK);
    let own_card = html(own_queue).await;
    assert!(own_card.contains("Заявку должен рассмотреть другой модератор"));
    assert!(!own_card.contains(&format!("action=\"{decision_path}\"")));
    assert_eq!(
        request(
            &app,
            "POST",
            &decision_path,
            &owner_cookie,
            ORIGIN,
            &format!("{body}&confirmed=yes"),
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT count(*) FROM book_registration_decisions WHERE book_id={book}")
        ),
        "0"
    );
    // Let SQLx finish releasing the row lock from the denied request while
    // the fixture changes the role through a separate PostgreSQL connection.
    let role_url = url.clone();
    tokio::task::spawn_blocking(move || {
        pg(
            &role_url,
            &format!(
                "UPDATE account_roles SET is_active=false WHERE user_id={owner} AND role='moderator'"
            ),
        )
    })
    .await
    .expect("deactivate the fixture moderator role");
    // The owner with a live administrator role can review their own registration.
    // Use a separate Book so the independent-reviewer assertions remain intact.
    let own_book: i64 = pg(
        &url,
        &format!(
            "INSERT INTO books
             (source_identity,target_language,title,visibility,visibility_status,
              registration_requires_review,owner_user_id,access_level)
             VALUES('ci:mod-reg-own:{nonce}','ru','Admin own book',
                    'draft','pending_moderation',true,{admin},'basic')
             RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let chapter = save_chapter(SaveChapterRequest {
        book_id: own_book as u64,
        chapter_id: None,
        number: 1,
        expected_revision: 0,
        title: "До регистрации",
        body: "Текст, сохранённый до одобрения.",
        access: "free",
        price_amount: 0,
        command_key: &"k".repeat(43),
    })
    .unwrap();
    let saved = PgAuthoring::new(pool.clone())
        .create_free_chapter(admin, &chapter)
        .await
        .unwrap();
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM chapter_first_release_events WHERE chapter_id={}",
                saved.chapter_id
            )
        ),
        "0"
    );
    let delayed = save_chapter(SaveChapterRequest {
        book_id: own_book as u64,
        chapter_id: None,
        number: 2,
        expected_revision: 0,
        title: "В отложке",
        body: "Не выпускать при одобрении.",
        access: "free",
        price_amount: 0,
        command_key: &"m".repeat(43),
    })
    .unwrap();
    let authoring = PgAuthoring::new(pool.clone());
    let staged = authoring
        .create_pending_free_chapter(admin, &delayed)
        .await
        .unwrap();
    assert!(authoring
        .owned_unpublished_free_chapter(admin, own_book, staged.chapter_id)
        .await
        .unwrap()
        .is_some());
    let edit = save_chapter(SaveChapterRequest {
        book_id: own_book as u64,
        chapter_id: Some(staged.chapter_id as u64),
        number: 2,
        expected_revision: staged.revision,
        title: "В отложке",
        body: "Изменённый отложенный текст.",
        access: "free",
        price_amount: 0,
        command_key: &"n".repeat(43),
    })
    .unwrap();
    let edited = authoring
        .edit_unpublished_free_chapter(admin, &edit)
        .await
        .unwrap();
    assert!(authoring
        .release_pending_free_chapter(
            admin,
            own_book,
            staged.chapter_id,
            edited.revision,
            edited.version_id,
        )
        .await
        .is_err());
    let own_path = format!("/moderation/books/{own_book}/registration");
    let own_page = html(
        request(
            &app,
            "GET",
            &format!("{queue_path}?q={own_book}"),
            &admin_cookie,
            ORIGIN,
            "",
        )
        .await,
    )
    .await;
    assert!(own_page.contains(&format!("action=\"{own_path}\"")));
    assert!(!own_page.contains("Заявку должен рассмотреть другой модератор"));
    assert_eq!(
        request(
            &app,
            "POST",
            &own_path,
            &admin_cookie,
            ORIGIN,
            &format!("{body}&confirmed=yes"),
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT reviewer_user_id || ':' || outcome FROM book_registration_decisions WHERE book_id={own_book}"
            )
        ),
        format!("{admin}:approved")
    );
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM chapter_first_release_events WHERE chapter_id={}",
                saved.chapter_id
            )
        ),
        "1"
    );
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM outbox_events WHERE dedupe_key='chapter-published:{}:{}'",
                saved.chapter_id, saved.version_id
            )
        ),
        "1"
    );
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT c.visibility || ':' || d.version_id FROM chapters c
                 JOIN chapter_working_drafts d ON d.chapter_id=c.id WHERE c.id={}",
                staged.chapter_id
            )
        ),
        format!("draft:{}", edited.version_id)
    );
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM chapter_first_release_events WHERE chapter_id={}",
                staged.chapter_id
            )
        ),
        "0"
    );
    assert_eq!(
        request(
            &app,
            "GET",
            &format!("/reader/{}", staged.chapter_id),
            "",
            ORIGIN,
            "",
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    let queue = request(&app, "GET", queue_path, &admin_cookie, ORIGIN, "").await;
    assert_eq!(queue.status(), StatusCode::OK);
    assert_eq!(queue.headers()[header::CACHE_CONTROL], "no-store");
    let content = html(queue).await;
    assert!(content.contains("&lt;script&gt;Await review&lt;/script&gt;"));
    assert!(!content.contains("<script>Await review</script>"));
    assert!(content.contains("Регистрация ("));
    assert!(content.contains(&decision_path));

    // Search is scoped to all pending Book requests before LIMIT 40, not a
    // client-side filter over the first 40 returned cards.
    let searched = request(
        &app,
        "GET",
        &format!("{queue_path}?q={book}"),
        &admin_cookie,
        ORIGIN,
        "",
    )
    .await;
    assert_eq!(searched.status(), StatusCode::OK);
    assert!(html(searched).await.contains(&decision_path));
    let missing = request(
        &app,
        "GET",
        &format!("{queue_path}?q=missing-review-title-{nonce}"),
        &admin_cookie,
        ORIGIN,
        "",
    )
    .await;
    assert_eq!(missing.status(), StatusCode::OK);
    assert!(!html(missing).await.contains(&decision_path));

    // Age-level restriction runs in PostgreSQL, before the 40-item limit.
    // The test Book is basic; 18+/21+ and legacy NULL must not match.
    for (tier, should_include) in [
        ("basic", true),
        ("adult", false),
        ("pro_adult", false),
        ("legacy", false),
    ] {
        let result = request(
            &app,
            "GET",
            &format!("{queue_path}?level={tier}"),
            &admin_cookie,
            ORIGIN,
            "",
        )
        .await;
        assert_eq!(result.status(), StatusCode::OK);
        assert_eq!(
            html(result).await.contains(&decision_path),
            should_include,
            "unexpected registration queue tier {tier}"
        );
    }
    assert_eq!(
        request(
            &app,
            "GET",
            &format!("{queue_path}?level=untrusted"),
            &admin_cookie,
            ORIGIN,
            "",
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );

    // Waiting-age is not the Book's 18+/21+ content rating. The initial
    // registration's waiting clock begins when its Book was created.
    let new_wait = request(
        &app,
        "GET",
        &format!("{queue_path}?wait=lt24"),
        &admin_cookie,
        ORIGIN,
        "",
    )
    .await;
    assert_eq!(new_wait.status(), StatusCode::OK);
    assert!(html(new_wait).await.contains(&decision_path));
    let old_wait = request(
        &app,
        "GET",
        &format!("{queue_path}?wait=gte72"),
        &admin_cookie,
        ORIGIN,
        "",
    )
    .await;
    assert_eq!(old_wait.status(), StatusCode::OK);
    assert!(!html(old_wait).await.contains(&decision_path));
    assert_eq!(
        request(
            &app,
            "GET",
            &format!("{queue_path}?wait=not-a-bucket"),
            &admin_cookie,
            ORIGIN,
            "",
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    // The on-screen 24h/72h totals are bound to a live moderator session.
    // An ordinary Book owner must not access that aggregate through the repo.
    let before_age = accounts
        .moderation_queue_age_summary(&session_token_digest(&admin_token))
        .await
        .unwrap();
    assert!(accounts
        .moderation_queue_age_summary(&session_token_digest(&owner_token))
        .await
        .is_err());
    pg(
        &url,
        &format!("UPDATE books SET created_at = now() - interval '5 days' WHERE id={book}"),
    );
    let after_age = accounts
        .moderation_queue_age_summary(&session_token_digest(&admin_token))
        .await
        .unwrap();
    assert!(
        after_age.registrations.at_least_24h > before_age.registrations.at_least_24h
            && after_age.registrations.at_least_72h > before_age.registrations.at_least_72h,
        "old initial registration must increment both aging counters"
    );
    let aged = request(
        &app,
        "GET",
        &format!("{queue_path}?level=basic&wait=gte72"),
        &admin_cookie,
        ORIGIN,
        "",
    )
    .await;
    assert_eq!(aged.status(), StatusCode::OK);
    let aged_html = html(aged).await;
    assert!(aged_html.contains(&decision_path));
    assert!(aged_html.contains("Контроль времени ожидания"));
    assert!(aged_html.contains("/moderation/covers?wait=gte72"));
    assert!(aged_html.contains("/moderation/books/deletions?wait=gte24"));
    let young_only = request(
        &app,
        "GET",
        &format!("{queue_path}?wait=lt24"),
        &admin_cookie,
        ORIGIN,
        "",
    )
    .await;
    assert_eq!(young_only.status(), StatusCode::OK);
    assert!(!html(young_only).await.contains(&decision_path));

    assert_eq!(
        request(
            &app, "POST", &format!("/moderation/books/{book}/visibility"),
            &admin_cookie, ORIGIN,
            &format!("csrf_token={csrf}&expected_status=pending_moderation&expected_revision=1&new_status=active")
        ).await.status(),
        StatusCode::CONFLICT,
        "generic visibility editor cannot bypass initial registration approval"
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT visibility||':'||visibility_status FROM books WHERE id={book}")
        ),
        "draft:pending_moderation"
    );
    // A legacy unfinished form must fail closed rather than mutate or render a second page.
    let confirmation = request(&app, "POST", &decision_path, &admin_cookie, ORIGIN, &body).await;
    assert_eq!(confirmation.status(), StatusCode::BAD_REQUEST);
    assert_eq!(confirmation.headers()[header::CACHE_CONTROL], "no-store");
    let confirm_html = html(confirmation).await;
    assert!(!confirm_html.contains("name=\"confirmed\" value=\"yes\""));
    assert!(!confirm_html.contains("Подтверждение решения"));
    assert!(confirm_html.contains("Вернуться в очередь"));
    assert_eq!(
        pg(
            &url,
            &format!("SELECT visibility_status FROM books WHERE id={book}")
        ),
        "pending_moderation",
        "unfinished legacy POST must not approve registration"
    );
    let confirmed_body = format!("{body}&confirmed=yes");
    assert_eq!(
        request(
            &app,
            "POST",
            &decision_path,
            &admin_cookie,
            ORIGIN,
            &confirmed_body
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        request(
            &app,
            "POST",
            &decision_path,
            &admin_cookie,
            ORIGIN,
            &confirmed_body
        )
        .await
        .status(),
        StatusCode::CONFLICT,
        "double decision must not rewrite reviewer or audit"
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT visibility||':'||visibility_status FROM books WHERE id={book}")
        ),
        "public:active",
        "approved registration opens the book even with zero chapters"
    );
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT reviewer_user_id FROM book_registration_decisions
             WHERE book_id={book} AND outcome='approved'"
            )
        ),
        admin.to_string()
    );
    let private_path = format!("/moderation/books/{book}/registration-history");
    assert_eq!(
        request(&app, "GET", &private_path, &owner_cookie, ORIGIN, "")
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    let private = html(request(&app, "GET", &private_path, &admin_cookie, ORIGIN, "").await).await;
    assert!(private.contains("Site Moderator"));
    assert!(private.contains(&admin.to_string()));
    assert_eq!(
        request(&app, "GET", &format!("/books/{book}"), "", ORIGIN, "")
            .await
            .status(),
        StatusCode::OK
    );
    let refused: i64 = pg(
        &url,
        &format!(
            "INSERT INTO books
             (source_identity,target_language,title,visibility,visibility_status,
              registration_requires_review,owner_user_id,access_level,created_at)
             VALUES('ci:mod-reg-rejected:{nonce}','ru','Refused','draft',
                    'pending_moderation',true,{owner},'basic',now()-interval '4 days') RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let rejected_path = format!("/moderation/books/{refused}/registration");
    assert_eq!(
        request(
            &app,
            "POST",
            &rejected_path,
            &admin_cookie,
            ORIGIN,
            &format!("csrf_token={csrf}&expected_revision=1&action=reject&confirmed=yes")
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    let reject_body =
        format!("csrf_token={csrf}&expected_revision=1&action=reject&reason=Incorrect+book");
    let rejected_preview = request(
        &app,
        "POST",
        &rejected_path,
        &admin_cookie,
        ORIGIN,
        &reject_body,
    )
    .await;
    assert_eq!(rejected_preview.status(), StatusCode::BAD_REQUEST);
    let rejected_html = html(rejected_preview).await;
    assert!(!rejected_html.contains("Incorrect book"));
    assert!(!rejected_html.contains("name=\"confirmed\" value=\"yes\""));
    assert_eq!(
        request(
            &app,
            "POST",
            &rejected_path,
            &admin_cookie,
            ORIGIN,
            &format!("{reject_body}&confirmed=yes")
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT visibility_status FROM books WHERE id={refused}")
        ),
        "hidden"
    );
    assert_eq!(
        pg(
            &url,
            &format!(
            "SELECT outcome||':'||reason FROM book_registration_decisions WHERE book_id={refused}"
        )
        ),
        "rejected:Incorrect book"
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT COUNT(*) FROM book_registration_decisions WHERE book_id={book}")
        ),
        "1"
    );
    // The owner learns *why* registration was rejected, not who reviewed it.
    let refused_status_path = format!("/me/books/{refused}/registration-status");
    assert_eq!(
        request(&app, "GET", &refused_status_path, "", ORIGIN, "")
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        request(&app, "GET", &refused_status_path, &admin_cookie, ORIGIN, "")
            .await
            .status(),
        StatusCode::NOT_FOUND,
        "site-role alone does not grant owner-facing application data"
    );
    let canonical_refused = format!("/books/{refused}");
    let closed = request(&app, "GET", &canonical_refused, &owner_cookie, ORIGIN, "").await;
    assert_eq!(closed.status(), StatusCode::OK);
    let closed_html = html(closed).await;
    assert!(closed_html.contains("Регистрация отклонена"));
    assert!(closed_html.contains("Incorrect book"));
    assert!(!closed_html.contains("Site Moderator"));
    let owner_status = request(&app, "GET", &refused_status_path, &owner_cookie, ORIGIN, "").await;
    assert_eq!(owner_status.status(), StatusCode::SEE_OTHER);
    assert_eq!(owner_status.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        owner_status.headers()[header::LOCATION].to_str().unwrap(),
        format!("/books/{refused}#book-state")
    );
    let owner_reason = closed_html;
    assert!(owner_reason.contains("Причина отказа"));
    assert!(owner_reason.contains("Incorrect book"));
    assert!(owner_reason.contains("Регистрация отклонена"));
    assert!(owner_reason.contains("Текущая видимость книги: скрыта"));
    assert!(owner_reason.contains("href=\"/support\">напишите в поддержку"));
    assert!(owner_reason.contains(&format!("номер книги {refused}")));
    let support = request(&app, "GET", "/support", &owner_cookie, ORIGIN, "").await;
    assert_eq!(support.status(), StatusCode::OK);
    assert_eq!(support.headers()[header::CACHE_CONTROL], "no-store");
    let support_html = html(support).await;
    assert!(
        support_html.contains("support-user-thread") || support_html.contains("support-workspace")
    );
    assert!(!owner_reason.contains("Site Moderator"));
    assert!(!owner_reason.contains(&format!("(#{admin})")));
    let accepted_status = request(
        &app,
        "GET",
        &format!("/me/books/{book}/registration-status"),
        &owner_cookie,
        ORIGIN,
        "",
    )
    .await;
    assert_eq!(accepted_status.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        accepted_status.headers()[header::LOCATION]
            .to_str()
            .unwrap(),
        format!("/books/{book}#book-state")
    );
    // Operational visibility changes do not rewrite immutable registration
    // approval, even if the Book is later hidden and held by site staff.
    let status_path = format!("/books/{book}");
    let visibility_path = format!("/moderation/books/{book}/visibility");
    assert_eq!(
        request(
            &app,
            "POST",
            &visibility_path,
            &admin_cookie,
            ORIGIN,
            &format!(
                "csrf_token={csrf}&expected_status=active&expected_revision=2&new_status=hidden"
            )
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    let hidden_status =
        html(request(&app, "GET", &status_path, &owner_cookie, ORIGIN, "").await).await;
    assert!(hidden_status.contains("Регистрация одобрена"));
    assert!(hidden_status.contains("Текущая видимость книги: скрыта"));
    assert!(!hidden_status.contains("Регистрация отклонена"));
    assert!(!hidden_status.contains("Причина отказа:"));
    assert!(!hidden_status.contains("Site Moderator"));

    let hold_path = format!("/moderation/books/{book}/hold");
    assert_eq!(
        request(
            &app,
            "POST",
            &hold_path,
            &admin_cookie,
            ORIGIN,
            &format!("csrf_token={csrf}&expected_hold=false&new_hold=true")
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    let held_status =
        html(request(&app, "GET", &status_path, &owner_cookie, ORIGIN, "").await).await;
    assert!(held_status.contains("Регистрация одобрена"));
    assert!(held_status.contains("Текущая видимость книги: скрыта"));
    assert!(held_status.contains("административное удержание"));
    assert!(!held_status.contains("Site Moderator"));
    assert_eq!(
        request(&app, "GET", &status_path, &admin_cookie, ORIGIN, "")
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT COUNT(*) FROM book_registration_decisions WHERE book_id={book}")
        ),
        "1",
        "a visibility change and hold must not create new review decisions"
    );
    // A site moderator can browse approved/refused applications across all
    // three queues, but neither the owner nor anonymous readers can inspect
    // the reviewer ledger. Filters apply before the page size in PostgreSQL.
    let reviewed_path = "/moderation/books/reviews";
    assert_eq!(
        request(&app, "GET", reviewed_path, "", ORIGIN, "")
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        request(&app, "GET", reviewed_path, &owner_cookie, ORIGIN, "")
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    let reviewed = request(&app, "GET", reviewed_path, &admin_cookie, ORIGIN, "").await;
    assert_eq!(reviewed.status(), StatusCode::OK);
    assert_eq!(reviewed.headers()[header::CACHE_CONTROL], "no-store");
    let reviewed_html = html(reviewed).await;
    assert!(reviewed_html.contains("Рассмотренные заявки"));
    assert!(reviewed_html.contains("Site Moderator"));
    assert!(reviewed_html.contains("Incorrect book"));
    assert!(reviewed_html.contains("&lt;script&gt;Await review&lt;/script&gt;"));

    let rejected_only = html(
        request(
            &app,
            "GET",
            "/moderation/books/reviews?kind=registration&outcome=rejected",
            &admin_cookie,
            ORIGIN,
            "",
        )
        .await,
    )
    .await;
    assert!(rejected_only.contains("Регистрация: Отклонено"));
    assert!(rejected_only.contains("Incorrect book"));
    assert!(rejected_only.contains("Refused"));
    assert!(!rejected_only.contains("&lt;script&gt;Await review&lt;/script&gt;"));

    let covers_only = html(
        request(
            &app,
            "GET",
            "/moderation/books/reviews?kind=cover&outcome=rejected",
            &admin_cookie,
            ORIGIN,
            "",
        )
        .await,
    )
    .await;
    assert!(!covers_only.contains("Incorrect book"));
    assert_eq!(
        request(
            &app,
            "GET",
            "/moderation/books/reviews?before=1.cover.0.2",
            &admin_cookie,
            ORIGIN,
            "",
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        request(
            &app,
            "GET",
            "/moderation/books/reviews?kind=unexpected",
            &admin_cookie,
            ORIGIN,
            "",
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert!(owner_reason.contains("Отправить на модерацию повторно"));
    let resubmit = format!("csrf_token={csrf}&expected_revision=2");
    assert_eq!(
        request(
            &app,
            "POST",
            &refused_status_path,
            &admin_cookie,
            ORIGIN,
            &resubmit
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        request(
            &app,
            "POST",
            &refused_status_path,
            &owner_cookie,
            "http://127.0.0.1:9999",
            &resubmit
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(
            &app,
            "POST",
            &refused_status_path,
            &owner_cookie,
            ORIGIN,
            &resubmit
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    let pending =
        html(request(&app, "GET", &refused_status_path, &owner_cookie, ORIGIN, "").await).await;
    assert!(pending.contains("Ожидает модерации"));
    assert!(!pending.contains("Отправить на модерацию повторно"));
    assert!(!pending.contains("Регистрация отклонена"));
    assert_eq!(
        request(&app, "GET", &format!("/books/{refused}"), "", ORIGIN, "")
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        request(
            &app,
            "POST",
            &refused_status_path,
            &owner_cookie,
            ORIGIN,
            &resubmit
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(pg(&url, &format!(
        "SELECT submission_revision||':'||previous_visibility_revision||':'||pending_visibility_revision
         FROM book_registration_resubmissions WHERE book_id={refused}"
    )), "1:2:3");
    let recent = html(
        request(
            &app,
            "GET",
            "/moderation/books/registrations?wait=lt24",
            &admin_cookie,
            ORIGIN,
            "",
        )
        .await,
    )
    .await;
    let overdue = html(
        request(
            &app,
            "GET",
            "/moderation/books/registrations?wait=gte72",
            &admin_cookie,
            ORIGIN,
            "",
        )
        .await,
    )
    .await;
    assert!(recent.contains("Refused"));
    assert!(!overdue.contains("Refused"));
    let approve = format!("csrf_token={csrf}&expected_revision=3&action=approve&confirmed=yes");
    assert_eq!(
        request(
            &app,
            "POST",
            &rejected_path,
            &admin_cookie,
            ORIGIN,
            &approve
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    let decisions = pg(
        &url,
        &format!(
            "SELECT string_agg(outcome,',' ORDER BY id)
         FROM book_registration_decisions WHERE book_id={refused}"
        ),
    );
    assert_eq!(decisions, "rejected,approved");
    pool.close().await;
}
