//! TEAM-01/S028: one active Team, explicit owner moves and database race fence.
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
        book_members::PgBookMembers, postgres::PgAuthoring,
        translation_team_books::PgTeamBooks, translation_team_invites::PgTeamInvites,
        translation_team_publication::PgTeamPublication, translation_teams::PgTranslationTeams,
        PgCatalog,
    },
    services::{authoring::new_book, translation_teams::TeamError},
};
use tor_contracts::access::BookRole;
use tor_reading::repositories::PgReader;

#[tokio::test]
#[ignore = "isolated, migrated PostgreSQL tor_ci"]
async fn s028_team_assignment_cas_concurrency_and_credit_reset() {
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated test database");
    assert!(url.ends_with("/tor_ci"), "never write outside disposable PG");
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
    invites.invite(other_id, b, &email, &invitation).await.unwrap();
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
    let duplicate = sqlx::query(
        "INSERT INTO translation_team_books(team_id,book_id,added_by_user_id)
         VALUES($1,$2,$3)",
    )
    .bind(b)
    .bind(book)
    .bind(owner_id)
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(
        duplicate.as_database_error().unwrap().constraint(),
        Some("translation_team_books_one_active")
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
        send(
            &app,
            "POST",
            &path,
            &owner,
            &form(a, b, true, &csrf),
        )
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
    let prior_credit: Option<i64> = sqlx::query_scalar(
        "SELECT public_credit_owner_user_id FROM translation_team_books
         WHERE team_id=$1 AND book_id=$2",
    )
    .bind(a)
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(prior_credit, Some(owner_id));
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
        let active: Vec<i64> = sqlx::query_scalar(
            "SELECT team_id FROM translation_team_books WHERE book_id=$1 AND is_active",
        )
        .bind(book)
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(active, if to == 0 { vec![] } else { vec![to] });
        let credits: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM translation_team_books
             WHERE book_id=$1 AND public_credit_owner_user_id IS NOT NULL",
        )
        .bind(book)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(credits, 0, "a prior public credit must not revive");
    }
    let historical: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM translation_team_books WHERE book_id=$1 AND NOT is_active",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(historical, 2);

    let (left, right) = tokio::join!(
        books.attach(owner_id, a, raced),
        books.attach(owner_id, b, raced),
    );
    assert!(
        (left == Ok(()) && right == Err(TeamError::Conflict))
            || (right == Ok(()) && left == Err(TeamError::Conflict)),
        "only one concurrent attach may commit: {left:?}, {right:?}"
    );
    let active_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM translation_team_books WHERE book_id=$1 AND is_active",
    )
    .bind(raced)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(active_count, 1);
    let members = PgBookMembers::new(pool.clone());
    assert_eq!(
        members.active_role(owner_id, book).await.unwrap(),
        Some(BookRole::Owner)
    );
    assert_eq!(members.active_role(other_id, book).await.unwrap(), None);
}
