//! S026 end-to-end: Team creates a private owner-owned entity, not Book ACL.
//! Reuse the existing registered S033 PostgreSQL HTTP test target.
use super::book_creation_fixture;
use super::{body, cookie, csrf_from_page, send, signup, ORIGIN};
use axum::http::{header, StatusCode};
use std::time::{SystemTime, UNIX_EPOCH};
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, session_token_digest},
};
use tor_books::repositories::{
    translation_team_invites::PgTeamInvites,
    translation_team_publication::PgTeamPublication,
    translation_teams::{PgTranslationTeams, TeamError, TeamSlugMatch},
    PgCatalog,
};
use tor_reading::repositories::PgReader;

#[tokio::test]
#[ignore = "disposable, migrated PostgreSQL tor_ci and normal HTTP account flows"]
async fn s026_team_creation_is_owner_only_and_never_grants_book_rights() {
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated PostgreSQL");
    assert!(url.ends_with("/tor_ci"), "never write to retained database");
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool();
    let accounts = PgAccounts::from_pool(pool.clone());
    let verified_accounts = accounts.clone();
    let app = tor_web::router_with_postgres_reading_auth(
        catalog,
        PgReader::new(pool.clone()),
        accounts,
        false,
        ORIGIN.to_owned(),
    );
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let owner_email = format!("s026-owner-{stamp}@example.invalid");
    let owner = signup(&app, &owner_email).await;
    let visitor = signup(&app, &format!("s026-other-{stamp}@example.invalid")).await;

    let fresh_home = body(send(&app, "GET", "/me", &owner, "").await).await;
    assert!(!fresh_home.contains("class=\"dashboard-nav__item\" href=\"/me/teams\""));
    let directory = body(send(&app, "GET", "/teams", &owner, "").await).await;
    assert!(directory.contains("href=\"/me/teams\""));

    let anonymous = send(&app, "GET", "/me/teams", "", "").await;
    assert_eq!(anonymous.status(), StatusCode::SEE_OTHER);
    assert_eq!(anonymous.headers()[header::CACHE_CONTROL], "no-store");
    let page = send(&app, "GET", "/me/teams", &owner, "").await;
    assert_eq!(page.status(), StatusCode::OK);
    assert_eq!(
        page.headers()["x-robots-tag"],
        "noindex, nofollow, noarchive"
    );
    let csrf_cookie = cookie(&page, "tor-dev-csrf=");
    let html = body(page).await;
    assert!(html.contains("class=\"account-main\""));
    assert!(html.contains("href=\"/me/teams\" aria-current=\"page\""));
    assert!(html.contains("У вас пока нет команд"));
    assert!(html.contains("Создайте команду или примите приглашение."));
    assert!(!html.contains("data-account-team="));
    assert!(html.contains("class=\"ui-input\" id=\"team-name\""));
    assert!(html.contains("class=\"ui-textarea\" id=\"team-description\""));
    let csrf = csrf_from_page(&html);
    let cookies = format!("{owner}; {csrf_cookie}");

    let request = format!("name=Team%3Cscript%3E&description=%3Csvg%3E&csrf_token={csrf}");
    let invalid = send(&app, "POST", "/me/teams", &owner, &request).await;
    assert_eq!(invalid.status(), StatusCode::FORBIDDEN, "no CSRF cookie");

    let created = send(&app, "POST", "/me/teams", &cookies, &request).await;
    assert_eq!(created.status(), StatusCode::SEE_OTHER);
    let route = created.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(route.starts_with("/me/teams/"));
    let detail = send(&app, "GET", &route, &cookies, "").await;
    assert_eq!(detail.status(), StatusCode::OK);
    assert_eq!(detail.headers()[header::CACHE_CONTROL], "no-store");
    let html = body(detail).await;
    assert!(html.contains("class=\"account-main\""));
    assert!(html.contains("href=\"/me/teams\" aria-current=\"location\""));
    assert!(html.contains("В команде пока нет других участников"));
    assert!(html.contains("Team&lt;script&gt;"));
    assert!(html.contains("&lt;svg&gt;"));
    assert!(!html.contains("<script>"));
    assert!(!html.contains("<svg>"));

    assert_eq!(
        send(&app, "GET", &route, &visitor, "").await.status(),
        StatusCode::NOT_FOUND,
        "another authenticated account cannot view the owner's Team"
    );
    assert_eq!(
        send(&app, "GET", &route, "", "").await.status(),
        StatusCode::SEE_OTHER
    );
    let other_list = body(send(&app, "GET", "/me/teams", &visitor, "").await).await;
    assert!(!other_list.contains("Team&lt;script&gt;"));
    assert!(other_list.contains("У вас пока нет команд"));
    assert!(!other_list.contains("data-account-team="));
    let owner_list = body(send(&app, "GET", "/me/teams", &cookies, "").await).await;
    assert!(owner_list.contains(&route));
    assert!(owner_list.contains("class=\"team-account-table\""));
    assert_eq!(owner_list.matches("data-account-team=").count(), 1);
    assert!(owner_list.contains("Владелец"));

    let duplicate = send(
        &app,
        "POST",
        "/me/teams",
        &cookies,
        &format!("name=team%3Cscript%3E&description=x&csrf_token={csrf}"),
    )
    .await;
    assert_eq!(duplicate.status(), StatusCode::CONFLICT);
    assert_eq!(
        send(
            &app,
            "POST",
            "/me/teams",
            &cookies,
            &format!("name=&csrf_token={csrf}"),
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );

    let id: i64 = route.rsplit('/').next().unwrap().parse().unwrap();
    let digest = session_token_digest(owner.split_once('=').unwrap().1);
    let actor = verified_accounts
        .active_session_user(&digest)
        .await
        .unwrap()
        .expect("verified owner from active session");
    let repository = PgTranslationTeams::new(pool.clone());
    let team = repository.owned(actor, id).await.unwrap();
    assert_eq!(team.owner_user_id, actor);
    assert_eq!(team.name, "Team<script>");
    assert!(repository.has_account_team_workspace(actor).await.unwrap());
    let owner_home = body(send(&app, "GET", "/me", &owner, "").await).await;
    assert!(owner_home.contains("class=\"dashboard-nav__item\" href=\"/me/teams\""));
    let visitor_home = body(send(&app, "GET", "/me", &visitor, "").await).await;
    assert!(!visitor_home.contains("class=\"dashboard-nav__item\" href=\"/me/teams\""));
    assert_eq!(
        repository.list_owned(actor).await.unwrap().len(),
        1,
        "duplicate form did not create another Team"
    );
    assert!(
        !body(send(&app, "GET", "/catalog", "", "").await)
            .await
            .contains("Team&lt;script&gt;"),
        "Team is not a public book entry"
    );
    assert!(
        !body(send(&app, "GET", "/me/books", &owner, "").await)
            .await
            .contains("Team&lt;script&gt;"),
        "Team did not create a Book permission or owner Book"
    );

    verified_accounts.revoke_session(&digest).await.unwrap();
    assert_eq!(
        send(&app, "GET", &route, &cookies, "").await.status(),
        StatusCode::SEE_OTHER,
        "revoked session must not open the Team cabinet"
    );
    // No production migrations, external HTTP or Book permissions were mutated.
}

#[tokio::test]
#[ignore = "disposable, migrated PostgreSQL tor_ci"]
async fn s026_team_slug_namespace_history_and_concurrent_claim() {
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated PostgreSQL");
    assert!(url.ends_with("/tor_ci"), "never write to retained database");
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
    let email_a = format!("team-slug-a-{stamp}@example.invalid");
    let email_b = format!("team-slug-b-{stamp}@example.invalid");
    let a = signup(&app, &email_a).await;
    let b = signup(&app, &email_b).await;
    let da = session_token_digest(a.split_once('=').unwrap().1);
    let db = session_token_digest(b.split_once('=').unwrap().1);
    let a_id = accounts.active_session_user(&da).await.unwrap().unwrap();
    let b_id = accounts.active_session_user(&db).await.unwrap().unwrap();
    let repo = PgTranslationTeams::new(pool.clone());
    let name = format!("Чернильный дом {stamp}");
    let team_a = repo.create(a_id, &name, "").await.unwrap().id;
    let team_b = repo.create(b_id, &name, "").await.unwrap().id;
    let first = repo.current_slug(a_id, team_a).await.unwrap();
    let second = repo.current_slug(b_id, team_b).await.unwrap();
    assert_eq!(first, format!("chernilnyy-dom-{stamp}"));
    assert!(second.starts_with(&format!("{first}-")));
    assert_ne!(first, second);
    let first_path = format!("/teams/{first}");
    for session in ["", b.as_str()] {
        assert_eq!(
            send(&app, "GET", &first_path, session, "").await.status(),
            StatusCode::NOT_FOUND
        );
    }
    let private = send(&app, "GET", &first_path, &a, "").await;
    assert_eq!(private.status(), StatusCode::OK);
    assert_eq!(private.headers()[header::CACHE_CONTROL], "no-store");
    assert!(body(private).await.contains(&name));

    for (input, expected) in [
        ("Moon Light", "moon-light"),
        ("Ёж и щука", "yozh-i-shchuka"),
        ("Settings", "team-settings"),
        ("123", "team-123"),
        ("中文", "team"),
        ("---", "team"),
    ] {
        let slug = book_creation_fixture::sql(
            &url,
            &format!("SELECT tor_team_slug_base('{}')", input.replace('\'', "''")),
        );
        assert_eq!(slug, expected);
    }
    assert_eq!(
        repo.resolve_member_slug(b_id, &first).await,
        Err(TeamError::Missing)
    );
    assert_eq!(
        repo.current_slug(b_id, team_a).await,
        Err(TeamError::Missing)
    );
    let invite = generate_session_token();
    let invites = PgTeamInvites::new(pool.clone());
    invites
        .invite(a_id, team_a, &email_b, &invite)
        .await
        .unwrap();
    invites.decide(b_id, &invite, true).await.unwrap();
    assert_eq!(
        repo.resolve_member_slug(b_id, &first).await.unwrap(),
        TeamSlugMatch {
            team_id: team_a,
            canonical_slug: first.clone(),
        }
    );

    book_creation_fixture::sql(
        &url,
        &format!("UPDATE translation_teams SET name='Renamed {stamp}' WHERE id={team_a}"),
    );
    assert_eq!(repo.current_slug(a_id, team_a).await.unwrap(), first);
    let desired = format!("ink-{stamp}");
    assert_eq!(
        repo.set_slug(b_id, &db, team_a, &first, &desired).await,
        Err(TeamError::Missing)
    );
    for invalid in ["settings", "Upper", "../escape", "a--b", "123", ""] {
        assert_eq!(
            repo.set_slug(a_id, &da, team_a, &first, invalid).await,
            Err(TeamError::Invalid)
        );
    }
    repo.set_slug(a_id, &da, team_a, &first, &desired)
        .await
        .unwrap();
    assert_eq!(
        repo.resolve_member_slug(a_id, &first).await.unwrap(),
        TeamSlugMatch {
            team_id: team_a,
            canonical_slug: desired.clone(),
        }
    );
    assert_eq!(
        repo.set_slug(a_id, &da, team_a, &first, "stale").await,
        Err(TeamError::Conflict)
    );
    assert_eq!(
        repo.set_slug(b_id, &db, team_b, &second, &first).await,
        Err(TeamError::Conflict),
        "another team cannot take a historical slug"
    );
    assert_eq!(repo.current_slug(b_id, team_b).await.unwrap(), second);
    assert_eq!(
        repo.set_slug(a_id, &da, team_a, &desired, &first).await,
        Err(TeamError::Conflict),
        "permanent redirect aliases cannot be reactivated"
    );

    let alias = send(&app, "GET", &first_path, &b, "").await;
    assert_eq!(alias.status(), StatusCode::MOVED_PERMANENTLY);
    let current_path = format!("/teams/{desired}");
    assert_eq!(
        alias.headers()[header::LOCATION].to_str().unwrap(),
        current_path
    );
    assert_eq!(
        send(&app, "GET", &first_path, "", "").await.status(),
        StatusCode::NOT_FOUND
    );
    let publication = PgTeamPublication::new(pool.clone());
    publication
        .set_team_public(a_id, &da, team_a, true)
        .await
        .unwrap();
    let alias = send(
        &app,
        "GET",
        &format!("{first_path}?sort=likes&page=2"),
        "",
        "",
    )
    .await;
    assert_eq!(alias.status(), StatusCode::MOVED_PERMANENTLY);
    assert_eq!(
        alias.headers()[header::LOCATION].to_str().unwrap(),
        format!("{current_path}?sort=likes&page=2")
    );
    assert_eq!(alias.headers()[header::CACHE_CONTROL], "no-store");
    let public = send(&app, "GET", &current_path, "", "").await;
    assert_eq!(public.status(), StatusCode::OK);
    let public = body(public).await;
    assert!(public.contains(&format!("Renamed {stamp}")));
    assert!(!public.contains("Управление командой"));
    assert!(public.contains("team-storefront__hero"));
    assert!(public.contains("team-storefront__tabs"));
    let roster_path = format!("{current_path}?tab=members");
    let hidden_roster = body(send(&app, "GET", &roster_path, "", "").await).await;
    assert!(!hidden_roster.contains(&format!("data-team-member=\"{b_id}\"")));
    publication
        .set_member_visibility(a_id, &da, team_a, Some(b_id), true)
        .await
        .unwrap();
    let roster = body(send(&app, "GET", &roster_path, "", "").await).await;
    assert!(roster.contains(&format!("data-team-member=\"{b_id}\"")));
    assert!(!roster.contains(&format!("data-team-member=\"{a_id}\"")));
    assert!(!roster.contains("/me/teams/"));
    assert_eq!(
        send(&app, "GET", &format!("{current_path}?tab=unknown"), "", "")
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let owner_view = body(send(&app, "GET", &current_path, &a, "").await).await;
    assert!(owner_view.contains("Статистика команды"));
    let member_view = body(send(&app, "GET", &current_path, &b, "").await).await;
    assert!(member_view.contains("Управление книгами"));
    assert!(!member_view.contains("Статистика команды"));
    publication
        .set_team_public(a_id, &da, team_a, false)
        .await
        .unwrap();
    assert_eq!(
        send(&app, "GET", &current_path, "", "").await.status(),
        StatusCode::NOT_FOUND
    );

    let race = format!("race-{stamp}");
    let (left, right) = tokio::join!(
        repo.set_slug(a_id, &da, team_a, &desired, &race),
        repo.set_slug(b_id, &db, team_b, &second, &race),
    );
    assert!(
        (left == Ok(()) && right == Err(TeamError::Conflict))
            || (right == Ok(()) && left == Err(TeamError::Conflict)),
        "only one concurrent slug claim may commit: {left:?}, {right:?}"
    );
    let a_current = repo.current_slug(a_id, team_a).await.unwrap();
    let b_current = repo.current_slug(b_id, team_b).await.unwrap();
    assert_ne!(a_current, b_current);
    assert_eq!(
        repo.resolve_member_slug(a_id, &first)
            .await
            .unwrap()
            .canonical_slug,
        a_current
    );
    let count = book_creation_fixture::sql(
        &url,
        &format!(
            "SELECT count(*) FROM translation_team_slugs
             WHERE team_id IN ({team_a},{team_b}) AND is_current"
        ),
    );
    assert_eq!(count, "2");

    // Deleting an isolated Team must not block fixture cleanup or free its URL.
    let deleted = repo
        .create(a_id, &format!("Deleted {stamp}"), "")
        .await
        .unwrap()
        .id;
    let retired = repo.current_slug(a_id, deleted).await.unwrap();
    book_creation_fixture::sql(
        &url,
        &format!("DELETE FROM translation_teams WHERE id={deleted}"),
    );
    assert_eq!(
        repo.resolve_member_slug(a_id, &retired).await,
        Err(TeamError::Missing)
    );
    assert_eq!(
        repo.set_slug(a_id, &da, team_a, &a_current, &retired).await,
        Err(TeamError::Conflict)
    );

    accounts.revoke_session(&da).await.unwrap();
    assert_eq!(
        repo.set_slug(a_id, &da, team_a, &a_current, "revoked")
            .await,
        Err(TeamError::Missing)
    );
}
