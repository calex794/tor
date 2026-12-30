//! S027 Team invite HTTP + isolated PostgreSQL acceptance; never production.
use super::{body, cookie, csrf_from_page, send, signup, ORIGIN};
use axum::http::{header, StatusCode};
use std::time::{SystemTime, UNIX_EPOCH};
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, session_token_digest},
};
use tor_books::repositories::{
    translation_team_invites::PgTeamInvites, translation_team_publication::PgTeamPublication,
    translation_teams::{PgTranslationTeams, TeamError},
    PgCatalog,
};
use tor_reading::repositories::PgReader;

fn token_from_html(html: &str) -> String {
    html.split("/me/teams/invites/")
        .nth(1)
        .expect("one-time invite link")
        .split('"')
        .next()
        .expect("link token")
        .to_owned()
}

#[tokio::test]
#[ignore = "requires disposable migrated PostgreSQL tor_ci"]
async fn s027_recipient_only_invites_idempotence_and_no_book_permissions() {
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated test PG");
    assert!(url.ends_with("/tor_ci"), "never write to retained PG");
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
    let recipient_email = format!("s027-recipient-{stamp}@example.invalid");
    let owner = signup(&app, &format!("s027-owner-{stamp}@example.invalid")).await;
    let recipient = signup(&app, &recipient_email).await;
    let stranger = signup(&app, &format!("s027-stranger-{stamp}@example.invalid")).await;
    let owner_page = send(&app, "GET", "/me/teams", &owner, "").await;
    let csrf_cookie = cookie(&owner_page, "tor-dev-csrf=");
    let csrf = csrf_from_page(&body(owner_page).await);
    let owner_cookies = format!("{owner}; {csrf_cookie}");
    let team = send(
        &app,
        "POST",
        "/me/teams",
        &owner_cookies,
        &format!("name=InvitationTest{stamp}&description=Team&csrf_token={csrf}"),
    )
    .await;
    assert_eq!(team.status(), StatusCode::SEE_OTHER);
    let team_path = team.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .to_owned();
    let detail = body(send(&app, "GET", &team_path, &owner_cookies, "").await).await;
    assert!(detail.contains("recipient_email"));
    let invite_path = format!("{team_path}/invites");
    let email = recipient_email.replace('@', "%40");
    let invite_form = format!("recipient_email={email}&csrf_token={csrf}");
    assert_eq!(
        send(&app, "POST", &invite_path, &owner, &invite_form)
            .await
            .status(),
        StatusCode::FORBIDDEN,
        "CSRF cookie is required"
    );
    assert_eq!(
        send(&app, "POST", &invite_path, &stranger, &invite_form)
            .await
            .status(),
        StatusCode::FORBIDDEN,
        "stranger must not create invite"
    );
    let create = send(&app, "POST", &invite_path, &owner_cookies, &invite_form).await;
    assert_eq!(create.status(), StatusCode::OK);
    assert_eq!(create.headers()[header::CACHE_CONTROL], "no-store");
    let token = token_from_html(&body(create).await);
    assert_eq!(token.len(), 43);
    let invite_url = format!("/me/teams/invites/{token}");
    assert_eq!(
        send(&app, "GET", &invite_url, &stranger, "").await.status(),
        StatusCode::NOT_FOUND,
        "bearer token alone cannot open another user's invite"
    );
    assert_eq!(
        send(&app, "GET", &invite_url, &owner, "").await.status(),
        StatusCode::NOT_FOUND,
        "inviter is not the invitee"
    );
    let shown = send(&app, "GET", &invite_url, &recipient, "").await;
    assert_eq!(shown.status(), StatusCode::OK);
    let recipient_csrf = cookie(&shown, "tor-dev-csrf=");
    let recipient_token = csrf_from_page(&body(shown).await);
    let recipient_cookies = format!("{recipient}; {recipient_csrf}");
    let accept_path = format!("{invite_url}/accept");
    let accept_form = format!("csrf_token={recipient_token}");
    assert_eq!(
        send(&app, "POST", &accept_path, &stranger, &accept_form)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&app, "POST", &accept_path, &recipient, &accept_form)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&app, "POST", &accept_path, &recipient_cookies, &accept_form)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        send(&app, "POST", &accept_path, &recipient_cookies, &accept_form)
            .await
            .status(),
        StatusCode::SEE_OTHER,
        "accept must be idempotent"
    );
    let team_html = body(send(&app, "GET", &team_path, &recipient, "").await).await;
    assert!(team_html.contains("Вы участник команды"));
    assert!(team_html.contains("href=\"/me/teams\" aria-current=\"location\""));
    assert!(
        !team_html.contains("recipient_email"),
        "members cannot invite"
    );
    let list = body(send(&app, "GET", "/me/teams", &recipient, "").await).await;
    assert!(list.contains(&team_path));
    assert!(list.contains("Участник</p>"));
    let recipient_digest = session_token_digest(recipient.split_once('=').unwrap().1);
    let recipient_id = verified_accounts
        .active_session_user(&recipient_digest)
        .await
        .unwrap()
        .unwrap();
    let joined = PgTeamInvites::new(pool.clone())
        .joined(recipient_id)
        .await
        .unwrap();
    assert_eq!(joined.len(), 1);
    assert_eq!(
        joined[0].0,
        team_path
            .rsplit('/')
            .next()
            .unwrap()
            .parse::<i64>()
            .unwrap()
    );
    assert_eq!(
        send(&app, "GET", &team_path, &stranger, "").await.status(),
        StatusCode::NOT_FOUND
    );
    assert!(
        !body(send(&app, "GET", "/me/books", &recipient, "").await)
            .await
            .contains("InvitationTest"),
        "Team membership grants no Book ownership or paid entitlement"
    );
    assert_eq!(
        send(&app, "POST", &invite_path, &owner_cookies, &invite_form)
            .await
            .status(),
        StatusCode::CONFLICT,
        "a member cannot be invited again"
    );
}

#[tokio::test]
#[ignore = "requires disposable migrated PostgreSQL tor_ci"]
async fn s027_applications_owner_review_and_invitation_race() {
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated test PG");
    assert!(url.ends_with("/tor_ci"), "never write to retained PG");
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
    let applicant_email = format!("s027-apply-{stamp}@example.invalid");
    let owner = signup(&app, &format!("s027-review-{stamp}@example.invalid")).await;
    let applicant = signup(&app, &applicant_email).await;
    let other = signup(&app, &format!("s027-outsider-{stamp}@example.invalid")).await;
    let digest = |session: &str| session_token_digest(session.split_once('=').unwrap().1);
    let od = digest(&owner);
    let ad = digest(&applicant);
    let xd = digest(&other);
    let owner_id = accounts.active_session_user(&od).await.unwrap().unwrap();
    let applicant_id = accounts.active_session_user(&ad).await.unwrap().unwrap();
    let other_id = accounts.active_session_user(&xd).await.unwrap().unwrap();

    let teams = PgTranslationTeams::new(pool.clone());
    let repo = PgTeamInvites::new(pool.clone());
    let publication = PgTeamPublication::new(pool.clone());
    let team = teams
        .create(owner_id, &format!("Applications {stamp}"), "")
        .await
        .unwrap()
        .id;
    assert_eq!(
        repo.apply(applicant_id, &ad, team).await,
        Err(TeamError::Missing)
    );
    assert_eq!(
        repo.set_applications_enabled(other_id, &xd, team, true).await,
        Err(TeamError::Missing)
    );
    repo.set_applications_enabled(owner_id, &od, team, true)
        .await
        .unwrap();
    assert_eq!(
        repo.apply(applicant_id, &ad, team).await,
        Err(TeamError::Missing),
        "opening recruitment cannot publish a private team"
    );
    publication
        .set_team_public(owner_id, &od, team, true)
        .await
        .unwrap();
    assert_eq!(
        repo.apply(owner_id, &od, team).await,
        Err(TeamError::Conflict)
    );

    let first = repo.apply(applicant_id, &ad, team).await.unwrap();
    assert_eq!(repo.apply(applicant_id, &ad, team).await.unwrap(), first);
    assert!(repo.joined(applicant_id).await.unwrap().is_empty());
    assert_eq!(
        repo.incoming_applications(owner_id, &od, team, None)
            .await
            .unwrap()[0]
            .id,
        first
    );
    assert_eq!(
        repo.incoming_applications(other_id, &xd, team, None).await,
        Err(TeamError::Missing)
    );
    assert_eq!(
        repo.decide_application(other_id, &xd, team, first, true)
            .await,
        Err(TeamError::Missing)
    );
    assert_eq!(
        repo.withdraw_application(other_id, &xd, team, first).await,
        Err(TeamError::Missing)
    );
    repo.withdraw_application(applicant_id, &ad, team, first)
        .await
        .unwrap();
    assert_eq!(
        repo.decide_application(owner_id, &od, team, first, true)
            .await,
        Err(TeamError::Conflict)
    );

    let second = repo.apply(applicant_id, &ad, team).await.unwrap();
    assert_ne!(first, second);
    repo.set_applications_enabled(owner_id, &od, team, false)
        .await
        .unwrap();
    repo.decide_application(owner_id, &od, team, second, false)
        .await
        .unwrap();
    assert_eq!(
        repo.apply(applicant_id, &ad, team).await,
        Err(TeamError::Missing)
    );
    let history = repo
        .outgoing_applications(applicant_id, &ad, None)
        .await
        .unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].status, "declined");
    assert_eq!(history[1].status, "withdrawn");
    assert!(
        repo.outgoing_applications(other_id, &xd, None)
            .await
            .unwrap()
            .is_empty()
    );

    repo.set_applications_enabled(owner_id, &od, team, true)
        .await
        .unwrap();
    let third = repo.apply(applicant_id, &ad, team).await.unwrap();
    let token = generate_session_token();
    repo.invite(owner_id, team, &applicant_email, &token)
        .await
        .unwrap();
    repo.decide_application(owner_id, &od, team, third, true)
        .await
        .unwrap();
    repo.decide_application(owner_id, &od, team, third, true)
        .await
        .unwrap();
    assert_eq!(
        repo.decide(applicant_id, &token, true).await,
        Err(TeamError::Conflict)
    );
    assert_eq!(
        repo.detail(applicant_id, &token).await.unwrap().state,
        "superseded"
    );
    let origin: (Option<i64>, bool) = sqlx::query_as(
        "SELECT application_id,invite_digest IS NOT NULL FROM translation_team_members
         WHERE team_id=$1 AND user_id=$2",
    )
    .bind(team)
    .bind(applicant_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(origin, (Some(third), false));

    let race_team = teams
        .create(owner_id, &format!("Race applications {stamp}"), "")
        .await
        .unwrap()
        .id;
    publication
        .set_team_public(owner_id, &od, race_team, true)
        .await
        .unwrap();
    repo.set_applications_enabled(owner_id, &od, race_team, true)
        .await
        .unwrap();
    let pending = repo.apply(applicant_id, &ad, race_team).await.unwrap();
    let race_token = generate_session_token();
    repo.invite(owner_id, race_team, &applicant_email, &race_token)
        .await
        .unwrap();
    let (request, invitation) = tokio::join!(
        repo.decide_application(owner_id, &od, race_team, pending, true),
        repo.decide(applicant_id, &race_token, true),
    );
    assert!(
        (request == Ok(()) && invitation == Err(TeamError::Conflict))
            || (request == Err(TeamError::Conflict) && invitation == Ok(race_team)),
        "only one admission wins: {request:?}, {invitation:?}"
    );
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM translation_team_members WHERE team_id=$1 AND user_id=$2",
    )
    .bind(race_team)
    .bind(applicant_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 1);
    let pending_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM translation_team_applications
         WHERE team_id=$1 AND applicant_user_id=$2 AND status='pending'",
    )
    .bind(race_team)
    .bind(applicant_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(pending_count, 0);
    assert_eq!(repo.joined(applicant_id).await.unwrap().len(), 2);
    let book_permissions: i64 =
        sqlx::query_scalar("SELECT count(*) FROM book_members WHERE user_id=$1 AND is_active")
            .bind(applicant_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(book_permissions, 0);
    accounts.revoke_session(&od).await.unwrap();
    assert_eq!(
        repo.set_applications_enabled(owner_id, &od, team, false)
            .await,
        Err(TeamError::Missing)
    );
}
