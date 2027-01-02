//! TEAM-01/S028: one active Team, explicit owner moves and database race fence.
#[path = "s028_team_assignment/bulk_opening.rs"]
mod bulk_opening;
use super::book_creation_fixture;
use super::{body, cookie, csrf_from_page, send, signup, ORIGIN};
use axum::http::StatusCode;
use std::time::{SystemTime, UNIX_EPOCH};
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, session_token_digest},
};
use tor_books::{
    repositories::{
        book_members::PgBookMembers, postgres::PgAuthoring, translation_team_books::PgTeamBooks,
        translation_team_invites::PgTeamInvites, translation_team_publication::PgTeamPublication,
        translation_teams::PgTranslationTeams, PgCatalog,
    },
    services::{authoring::new_book, translation_teams::TeamError},
};
use tor_contracts::access::BookRole;
use tor_reading::repositories::PgReader;

#[tokio::test]
#[ignore = "isolated, migrated PostgreSQL tor_ci"]
async fn s028_team_assignment_cas_concurrency_and_credit_reset() {
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated test database");
    assert!(
        url.ends_with("/tor_ci"),
        "never write outside disposable PG"
    );
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool();
    let accounts = PgAccounts::from_pool(pool.clone());
    let app = tor_web::router_with_postgres_reading_auth(
        catalog,
        PgReader::new(pool.clone()),
        accounts.clone(),
        false,
        ORIGIN.to_owned(),
    );
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let email = format!("team01-book-{stamp}@example.invalid");
    let owner = signup(&app, &email).await;
    let other = signup(&app, &format!("team01-other-{stamp}@example.invalid")).await;
    let digest = |session: &str| session_token_digest(session.split_once('=').unwrap().1);
    let owner_id = accounts
        .active_session_user(&digest(&owner))
        .await
        .unwrap()
        .unwrap();
    let other_id = accounts
        .active_session_user(&digest(&other))
        .await
        .unwrap()
        .unwrap();
    book_creation_fixture::sql(
        &url,
        &format!("UPDATE users SET can_create_books=true WHERE id={owner_id} RETURNING id"),
    );
    let teams = PgTranslationTeams::new(pool.clone());
    let a = teams
        .create(owner_id, &format!("Team01 A {stamp}"), "")
        .await
        .unwrap()
        .id;
    let b = teams
        .create(other_id, &format!("Team01 B {stamp}"), "")
        .await
        .unwrap()
        .id;
    let c = teams
        .create(other_id, &format!("Team01 C {stamp}"), "")
        .await
        .unwrap()
        .id;
    let invites = PgTeamInvites::new(pool.clone());
    let invitation = generate_session_token();
    invites
        .invite(other_id, b, &email, &invitation)
        .await
        .unwrap();
    invites.decide(owner_id, &invitation, true).await.unwrap();

    let authoring = PgAuthoring::new(pool.clone());
    let draft = new_book(
        &format!("ci:team01:book:{stamp}"),
        "ru",
        &format!("Team01 Book {stamp}"),
        &generate_session_token(),
    )
    .unwrap();
    let book = authoring.create_owned_book(owner_id, &draft).await.unwrap();
    let raced_draft = new_book(
        &format!("ci:team01:race:{stamp}"),
        "ru",
        &format!("Team01 Race {stamp}"),
        &generate_session_token(),
    )
    .unwrap();
    let raced = authoring
        .create_owned_book(owner_id, &raced_draft)
        .await
        .unwrap();
    let books = PgTeamBooks::new(pool.clone());
    books.attach(owner_id, a, book).await.unwrap();
    assert_eq!(
        books.attach(owner_id, b, book).await,
        Err(TeamError::Conflict)
    );
    // The invariant also protects direct SQL, not only the application.
    book_creation_fixture::sql(
        &url,
        &format!(
            "DO $assignment$ DECLARE violated text; BEGIN
             INSERT INTO translation_team_books(team_id,book_id,added_by_user_id)
             VALUES({b},{book},{owner_id});
             RAISE EXCEPTION 'duplicate active link accepted';
             EXCEPTION WHEN unique_violation THEN
             GET STACKED DIAGNOSTICS violated = CONSTRAINT_NAME;
             IF violated IS DISTINCT FROM 'translation_team_books_one_active' THEN
                 RAISE;
             END IF;
             END; $assignment$;"
        ),
    );

    let start = send(&app, "GET", "/me/teams", &owner, "").await;
    let csrf_cookie = cookie(&start, "tor-dev-csrf=");
    let csrf = csrf_from_page(&body(start).await);
    let owner_cookies = format!("{owner}; {csrf_cookie}");
    let other_start = send(&app, "GET", "/me/teams", &other, "").await;
    let other_cookie = cookie(&other_start, "tor-dev-csrf=");
    let other_csrf = csrf_from_page(&body(other_start).await);
    let other_cookies = format!("{other}; {other_cookie}");
    let path = format!("/me/books/{book}/settings/team");
    let settings = format!("/me/books/{book}/settings?tab=team");
    let owner_settings = send(&app, "GET", &settings, &owner, "").await;
    assert_eq!(owner_settings.status(), StatusCode::OK);
    let html = body(owner_settings).await;
    assert!(html.contains(&format!(r#"action="{path}""#)));
    assert!(html.contains(&format!(r#"name="expected_team_id" value="{a}""#)));
    assert!(html.contains(&format!(r#"name="target_team_id" value="{a}" checked"#)));
    assert!(html.contains(&format!(r#"name="target_team_id" value="{b}""#)));
    assert!(!html.contains(&format!(r#"name="target_team_id" value="{c}""#)));
    assert!(html.contains(r#"name="confirm_transfer" value="true""#));
    assert_eq!(
        send(&app, "GET", &settings, &other, "").await.status(),
        StatusCode::NOT_FOUND
    );
    let form = |expected: i64, target: i64, confirm: bool, token: &str| {
        format!(
            "expected_team_id={expected}&target_team_id={target}&confirm_transfer={confirm}&csrf_token={token}"
        )
    };
    for (expected, target, confirm, status) in [
        (a, b, false, StatusCode::BAD_REQUEST),
        (0, b, true, StatusCode::CONFLICT),
        (a, c, true, StatusCode::NOT_FOUND),
    ] {
        assert_eq!(
            send(
                &app,
                "POST",
                &path,
                &owner_cookies,
                &form(expected, target, confirm, &csrf),
            )
            .await
            .status(),
            status
        );
    }
    assert_eq!(
        send(&app, "POST", &path, &owner, &form(a, b, true, &csrf),)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(
            &app,
            "POST",
            &path,
            &other_cookies,
            &form(a, b, true, &other_csrf),
        )
        .await
        .status(),
        StatusCode::NOT_FOUND,
        "owning the target Team gives no right to move another owner's Book"
    );
    let publication = PgTeamPublication::new(pool.clone());
    publication
        .set_book_credit(owner_id, &digest(&owner), a, book, true)
        .await
        .unwrap();
    // An unchanged assignment must not invalidate previously granted credit.
    assert_eq!(
        send(
            &app,
            "POST",
            &path,
            &owner_cookies,
            &form(a, a, false, &csrf),
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    let prior_credit = book_creation_fixture::sql(
        &url,
        &format!(
            "SELECT public_credit_owner_user_id FROM translation_team_books
             WHERE team_id={a} AND book_id={book}"
        ),
    );
    assert_eq!(prior_credit, owner_id.to_string());
    for (from, to, confirm) in [(a, b, true), (b, a, true), (a, 0, false)] {
        assert_eq!(
            send(
                &app,
                "POST",
                &path,
                &owner_cookies,
                &form(from, to, confirm, &csrf),
            )
            .await
            .status(),
            StatusCode::SEE_OTHER
        );
        let active = book_creation_fixture::sql(
            &url,
            &format!(
                "SELECT team_id FROM translation_team_books WHERE book_id={book} AND is_active"
            ),
        );
        assert_eq!(
            active,
            if to == 0 {
                String::new()
            } else {
                to.to_string()
            }
        );
        let credits = book_creation_fixture::sql(
            &url,
            &format!(
                "SELECT count(*) FROM translation_team_books
                 WHERE book_id={book} AND public_credit_owner_user_id IS NOT NULL"
            ),
        );
        assert_eq!(credits, "0", "a prior public credit must not revive");
    }
    let detached_settings = body(send(&app, "GET", &settings, &owner, "").await).await;
    assert!(detached_settings.contains(r#"name="target_team_id" value="0" checked"#));
    assert!(!detached_settings.contains("name=\"confirm_transfer\""));

    let historical = book_creation_fixture::sql(
        &url,
        &format!(
            "SELECT count(*) FROM translation_team_books WHERE book_id={book} AND NOT is_active"
        ),
    );
    assert_eq!(historical, "2");

    let (left, right) = tokio::join!(
        books.attach(owner_id, a, raced),
        books.attach(owner_id, b, raced),
    );
    assert!(
        (left == Ok(()) && right == Err(TeamError::Conflict))
            || (right == Ok(()) && left == Err(TeamError::Conflict)),
        "only one concurrent attach may commit: {left:?}, {right:?}"
    );
    // TEAM-05: selection must show the caller's own books only and mark an
    // existing other-Team association rather than silently moving it.
    use tor_books::services::translation_teams::{TeamAssignmentService, TeamBookEdit};
    let service = TeamAssignmentService::new(books.clone());
    let session = digest(&owner);
    let picker = service
        .owned_picker(owner_id, &session, a, "", None, 1)
        .await
        .unwrap();
    assert_eq!(picker.len(), 1);
    assert_eq!(picker[0].id, raced);
    assert!(picker[0].current_team_id.is_some());
    let next = service
        .owned_picker(owner_id, &session, a, "", Some(raced), 1)
        .await
        .unwrap();
    assert_eq!(next[0].id, book);
    assert_eq!(next[0].current_team_id, None);
    let searched = service
        .owned_picker(owner_id, &session, a, &book.to_string(), None, 24)
        .await
        .unwrap();
    assert_eq!(searched.len(), 1);
    assert_eq!(searched[0].id, book);
    assert_eq!(
        service
            .owned_picker(other_id, &digest(&other), a, "", None, 24)
            .await,
        Err(TeamError::Missing)
    );
    let options = service
        .owned_team_options(owner_id, &session, book)
        .await
        .unwrap();
    assert_eq!(options.current_team_id, None);
    assert!(options
        .teams
        .iter()
        .any(|team| team.id == a && team.eligible));
    assert!(options
        .teams
        .iter()
        .any(|team| team.id == b && team.eligible));
    assert!(!options.teams.iter().any(|team| team.id == c));
    assert_eq!(
        service
            .owned_team_options(other_id, &digest(&other), book)
            .await,
        Err(TeamError::Missing)
    );
    let add = TeamBookEdit {
        book_id: book,
        was_selected: false,
        selected: true,
    };
    let stale = TeamBookEdit {
        book_id: raced,
        was_selected: false,
        selected: true,
    };
    // First row would succeed, second is stale. The entire batch rolls back.
    assert_eq!(
        service
            .save_owned_picker(owner_id, &session, a, &[stale, add])
            .await,
        Err(TeamError::Conflict)
    );
    let current = |book_id| service.owned_team_options(owner_id, &session, book_id);
    assert_eq!(current(book).await.unwrap().current_team_id, None);
    service
        .save_owned_picker(owner_id, &session, a, &[add])
        .await
        .unwrap();
    assert_eq!(current(book).await.unwrap().current_team_id, Some(a));
    let remove = TeamBookEdit {
        book_id: book,
        was_selected: true,
        selected: false,
    };
    service
        .save_owned_picker(owner_id, &session, a, &[remove])
        .await
        .unwrap();
    assert_eq!(current(book).await.unwrap().current_team_id, None);
    assert_eq!(
        service
            .save_owned_picker(owner_id, &session, a, &[add, add])
            .await,
        Err(TeamError::Invalid)
    );

    let slug = teams.current_slug(owner_id, a).await.unwrap();
    let storefront = format!("/teams/{slug}");
    let dialog_path = format!("{storefront}?pick=true");
    let selection = format!("/me/teams/{a}/books/selection");
    let ordinary = send(&app, "GET", &storefront, &owner, "").await;
    assert_eq!(ordinary.status(), StatusCode::OK);
    assert!(ordinary.headers()["content-security-policy"]
        .to_str()
        .unwrap()
        .contains("script-src 'none'"));
    let dialog = send(&app, "GET", &dialog_path, &owner, "").await;
    assert_eq!(dialog.status(), StatusCode::OK);
    assert_eq!(dialog.headers()["cache-control"], "no-store");
    let csp = dialog.headers()["content-security-policy"]
        .to_str()
        .unwrap();
    for directive in [
        "default-src 'none'",
        "script-src 'self'",
        "style-src 'self'",
        "img-src 'self'",
        "form-action 'self'",
        "base-uri 'none'",
        "frame-ancestors 'none'",
    ] {
        assert!(csp.contains(directive), "{csp}");
    }
    assert!(!csp.contains("unsafe-inline"));
    assert!(!csp.contains("unsafe-eval"));
    let dialog_html = body(dialog).await;
    assert!(dialog_html.contains("data-team-book-picker"));
    assert!(dialog_html.contains(&format!(r#"name="shown" value="{book}:0""#)));
    assert!(dialog_html.contains(&format!(r#"action="{selection}""#)));
    let denied = send(&app, "GET", &dialog_path, &other, "").await;
    assert_eq!(denied.status(), StatusCode::NOT_FOUND);
    assert!(denied.headers()["content-security-policy"]
        .to_str()
        .unwrap()
        .contains("script-src 'none'"));
    assert!(!body(denied).await.contains("data-team-book-picker"));
    let attach = format!("csrf_token={csrf}&shown={book}%3A0&selected={book}");
    assert_eq!(
        send(&app, "POST", &selection, &owner, &attach)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&app, "POST", &selection, &owner_cookies, &attach)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    let selected_html = body(send(&app, "GET", &dialog_path, &owner, "").await).await;
    assert!(selected_html.contains(&format!(r#"name="selected" value="{book}" checked"#)));
    let detach = format!("csrf_token={csrf}&shown={book}%3A1");
    assert_eq!(
        send(&app, "POST", &selection, &owner_cookies, &detach)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    let stale = format!("csrf_token={csrf}&shown={raced}%3A0&selected={raced}");
    assert_eq!(
        send(&app, "POST", &selection, &owner_cookies, &stale)
            .await
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(current(book).await.unwrap().current_team_id, None);

    let active_count = book_creation_fixture::sql(
        &url,
        &format!("SELECT count(*) FROM translation_team_books WHERE book_id={raced} AND is_active"),
    );
    assert_eq!(active_count, "1");
    let members = PgBookMembers::new(pool.clone());
    assert_eq!(
        members.active_role(owner_id, book).await.unwrap(),
        Some(BookRole::Owner)
    );
    assert_eq!(members.active_role(other_id, book).await.unwrap(), None);

    // UI-CONSISTENCY-01: an owner-reviewed batch may have independent
    // outcomes when another assignment changes between review and apply.
    let index = send(&app, "GET", "/me/books", &owner_cookies, "").await;
    assert_eq!(index.status(), StatusCode::OK);
    let html = body(index).await;
    let snapshot = html
        .split("name=\"snapshot\" value=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let route = "/me/books/bulk-team";
    let selection =
        format!("snapshot={snapshot}&mode=explicit&ids={book}%2C{raced}&csrf_token={csrf}");
    let choose = format!("action=choose&{selection}");
    let result = send(&app, "POST", route, &owner_cookies, &choose).await;
    assert_eq!(result.status(), StatusCode::OK);
    let options = body(result).await;
    for id in [0, a, b] {
        assert!(options.contains(&format!("<option value=\"{id}\">")));
    }
    assert!(!options.contains(&format!("<option value=\"{c}\">")));
    let forbidden = format!("action=preview&{selection}&target_team_id={c}");
    assert_eq!(
        send(&app, "POST", route, &owner_cookies, &forbidden)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&app, "POST", route, &owner, &choose).await.status(),
        StatusCode::FORBIDDEN
    );

    let previous = current(raced).await.unwrap().current_team_id.unwrap();
    let target = if previous == a { b } else { a };
    let review = format!("action=preview&{selection}&target_team_id={target}");
    let result = send(&app, "POST", route, &owner_cookies, &review).await;
    assert_eq!(result.status(), StatusCode::OK);
    let reviewed = body(result).await;
    assert!(reviewed.contains("Будет изменено: 2"));
    assert!(reviewed.contains("Переносов в другую команду: 1"));
    assert_eq!(current(book).await.unwrap().current_team_id, None);
    assert_eq!(
        current(raced).await.unwrap().current_team_id,
        Some(previous)
    );

    fn plan_token(html: &str) -> &str {
        html.split("name=\"plan\" value=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
    }
    let key = plan_token(&reviewed);
    let foreign = format!("action=apply&plan={key}&csrf_token={other_csrf}");
    assert_eq!(
        send(&app, "POST", route, &other_cookies, &foreign)
            .await
            .status(),
        StatusCode::CONFLICT
    );
    service
        .assign_owned(
            owner_id,
            &session,
            raced,
            tor_books::services::translation_teams::TeamAssignmentChange {
                expected_team_id: Some(previous),
                target_team_id: None,
                confirm_transfer: false,
            },
        )
        .await
        .unwrap();

    let apply = format!("action=apply&plan={key}&csrf_token={csrf}");
    let result = send(&app, "POST", route, &owner_cookies, &apply).await;
    assert_eq!(result.status(), StatusCode::OK);
    assert!(body(result)
        .await
        .contains("Успешно: 1. Пропущено: 1. Ошибок: 0."));
    assert_eq!(current(book).await.unwrap().current_team_id, Some(target));
    assert_eq!(current(raced).await.unwrap().current_team_id, None);
    assert_eq!(
        send(&app, "POST", route, &owner_cookies, &apply)
            .await
            .status(),
        StatusCode::CONFLICT
    );

    // Filter the actual active association before snapshot and pagination.
    for (id, expected) in [(target, true), (0, false), (c, false)] {
        let team = if id == 0 { "none".into() } else { id.to_string() };
        let path = format!("/me/books?q={book}&team={team}");
        let result = send(&app, "GET", &path, &owner_cookies, "").await;
        assert_eq!(result.status(), StatusCode::OK);
        let html = body(result).await;
        assert_eq!(
            html.contains(&format!("class=\"author-book-link\" href=\"/books/{book}\"")),
            expected
        );
    }
    let path = format!("/me/books?q={raced}&team=none");
    let result = send(&app, "GET", &path, &owner_cookies, "").await;
    assert_eq!(result.status(), StatusCode::OK);
    let html = body(result).await;
    assert!(html.contains(&format!("class=\"author-book-link\" href=\"/books/{raced}\"")));
    assert!(html.contains(&format!("<option value=\"{target}\">")));
    assert_eq!(
        send(&app, "GET", "/me/books?team=-1", &owner_cookies, "").await.status(),
        StatusCode::BAD_REQUEST
    );

    // A new plan can assign the remaining book, then remove both links.
    for (target_id, changed) in [(target, 1), (0, 2)] {
        let review = format!("action=preview&{selection}&target_team_id={target_id}");
        let result = send(&app, "POST", route, &owner_cookies, &review).await;
        assert_eq!(result.status(), StatusCode::OK);
        let html = body(result).await;
        assert!(html.contains(&format!("Будет изменено: {changed}")));
        let apply = format!("action=apply&plan={}&csrf_token={csrf}", plan_token(&html));
        let result = send(&app, "POST", route, &owner_cookies, &apply).await;
        assert_eq!(result.status(), StatusCode::OK);
        assert!(body(result).await.contains(&format!("Успешно: {changed}.")));
        for id in [book, raced] {
            assert_eq!(
                current(id).await.unwrap().current_team_id,
                (target_id != 0).then_some(target_id)
            );
        }
    }
    assert_eq!(
        members.active_role(owner_id, book).await.unwrap(),
        Some(BookRole::Owner)
    );
    assert_eq!(members.active_role(other_id, book).await.unwrap(), None);
    bulk_opening::run(&app, &authoring, owner_id, &owner, &owner_cookies, &csrf, [book, raced]).await;
}
