//! Site registration moderation has a separate review, not visibility bypass.
use super::*;
use tor_accounts::repositories::{
    moderation_books::ModerationBooksError, moderation_card_info::ModerationCardKind,
};

#[path = "registration_cases/activation.rs"]
mod activation;
#[path = "registration_cases/admin_preview.rs"]
mod admin_preview;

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
    admin_preview::verify(&app, &accounts, &url, nonce, book, admin, &admin_cookie).await;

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
    assert!(own_card.contains("Контроль времени ожидания"));
    assert!(!own_card.contains("admin-queue-card__body"));
    assert!(matches!(
        accounts
            .admin_moderation_card_infos(
                &session_token_digest(&owner_token),
                ModerationCardKind::Registration,
                &[(book, 1)],
            )
            .await,
        Err(ModerationBooksError::Denied)
    ));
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
    activation::approved_book_with_prepared_and_staged_chapters(
        &app,
        &PgAuthoring::new(pool.clone()),
        &url,
        admin,
        &admin_cookie,
        nonce,
        &body,
    )
    .await;
    let queue = request(&app, "GET", queue_path, &admin_cookie, ORIGIN, "").await;
    assert_eq!(queue.status(), StatusCode::OK);
    assert_eq!(queue.headers()[header::CACHE_CONTROL], "no-store");
    let content = html(queue).await;
    assert!(content.contains("&lt;script&gt;Await review&lt;/script&gt;"));
    assert!(!content.contains("<script>Await review</script>"));
    assert!(content.contains("Регистрация ("));
    assert!(content.contains("admin-queue-card__body"));
    assert!(content.contains(&format!(r#"href="/books/{book}""#)));
    assert!(content.contains(&format!(r#"href="/odmen/users?q={owner}""#)));
    assert!(content.contains(&format!("Book Owner (#{owner})")));
    assert!(content.contains("Возраст: Без ограничений"));
    assert!(!content.contains("Контроль времени ожидания"));
    let infos = accounts
        .admin_moderation_card_infos(
            &session_token_digest(&admin_token),
            ModerationCardKind::Registration,
            &[(book, 1), (book, 2)],
        )
        .await
        .unwrap();
    assert_eq!(infos.len(), 1);
    let info = infos.get(&(book, 1)).unwrap();
    assert_eq!(info.actor_id, Some(owner));
    assert!(info.actor_exists);
    assert_eq!(info.actor_label.as_deref(), Some("Book Owner"));
    assert_eq!(info.access_level.as_deref(), Some("basic"));
    assert!(!infos.contains_key(&(book, 2)));
    assert!(matches!(
        accounts
            .admin_moderation_card_infos(
                &session_token_digest(&admin_token),
                ModerationCardKind::Registration,
                &[(book, 1); 41],
            )
            .await,
        Err(ModerationBooksError::Invalid)
    ));
    assert_eq!(
        content
            .matches(&format!("action=\"{decision_path}\""))
            .count(),
        2
    );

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
    assert!(!aged_html.contains("Контроль времени ожидания"));
    assert!(aged_html.contains("/moderation/books/alerts"));
    assert!(aged_html.contains("name=\"wait\""));
    assert!(aged_html.contains("Ожидание: 5 д."));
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
    let held_admin = request(&app, "GET", &status_path, &admin_cookie, ORIGIN, "").await;
    assert_eq!(held_admin.status(), StatusCode::OK);
    let held_admin = html(held_admin).await;
    assert!(held_admin.contains("Административный просмотр"));
    assert!(held_admin.contains("административное удержание"));
    assert!(!held_admin.contains("book-hero-actions__follow"));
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
    assert!(owner_reason.contains(&format!(r#"name="csrf_token" value="{csrf}""#)));
    assert!(owner_reason.contains(r#"name="expected_revision" value="2""#));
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
    let resubmitted = request(
        &app,
        "POST",
        &refused_status_path,
        &owner_cookie,
        ORIGIN,
        &resubmit,
    )
    .await;
    assert_eq!(resubmitted.status(), StatusCode::SEE_OTHER);
    assert_eq!(resubmitted.headers()[header::CACHE_CONTROL], "no-store");
    let location = resubmitted.headers()[header::LOCATION].to_str().unwrap();
    assert_eq!(location, format!("{canonical_refused}#book-state"));
    let pending = request(&app, "GET", &canonical_refused, &owner_cookie, ORIGIN, "").await;
    assert_eq!(pending.status(), StatusCode::OK);
    assert_eq!(pending.headers()[header::CACHE_CONTROL], "no-store");
    let pending = html(pending).await;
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
