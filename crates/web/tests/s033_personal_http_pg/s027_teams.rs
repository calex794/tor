//! S027 Team invite HTTP + isolated PostgreSQL acceptance; never production.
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
    translation_teams::{PgTranslationTeams, TeamError},
    PgCatalog,
};
use tor_reading::repositories::PgReader;
use tor_social::repositories::notifications::PgNotifications;

async fn deliver_notices(notifications: &PgNotifications) {
    for _ in 0..10 {
        if notifications.deliver_pending(100).await.unwrap() == 0 {
            break;
        }
    }
}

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
    let user_id = |session: &str| session_token_digest(session.split_once('=').unwrap().1);
    let owner_id = verified_accounts
        .active_session_user(&user_id(&owner))
        .await
        .unwrap()
        .unwrap();
    let recipient_digest = user_id(&recipient);
    let recipient_id = verified_accounts
        .active_session_user(&recipient_digest)
        .await
        .unwrap()
        .unwrap();
    let stranger_id = verified_accounts
        .active_session_user(&user_id(&stranger))
        .await
        .unwrap()
        .unwrap();
    let notifications = PgNotifications::new(pool.clone());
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
    let inbox = body(send(&app, "GET", "/me/teams", &recipient, "").await).await;
    assert!(inbox.contains("Входящие приглашения"));
    assert!(inbox.contains(&format!("InvitationTest{stamp}")));
    assert!(
        !inbox.contains(&token),
        "raw token must not appear in the inbox"
    );
    let inbox_reference = inbox
        .split("/me/teams/invites/inbox-")
        .nth(1)
        .unwrap()
        .split('/')
        .next()
        .unwrap();
    let inbox_accept = format!("/me/teams/invites/inbox-{inbox_reference}/accept");
    let invitations = PgTeamInvites::new(pool.clone());
    assert_eq!(
        invitations
            .incoming_invites(recipient_id, &[0; 32], None)
            .await
            .unwrap_err(),
        TeamError::Missing
    );
    deliver_notices(&notifications).await;
    let recipient_bells = notifications.list(recipient_id, None, 100).await.unwrap();
    assert_eq!(
        recipient_bells
            .iter()
            .filter(|n| n.kind == "team_invite" && n.url == "/me/teams#team-invites")
            .count(),
        1
    );
    assert!(notifications
        .list(stranger_id, None, 100)
        .await
        .unwrap()
        .iter()
        .all(|n| n.kind != "team_invite"));
    let other_inbox = body(send(&app, "GET", "/me/teams", &stranger, "").await).await;
    assert!(!other_inbox.contains(&format!("InvitationTest{stamp}")));
    assert!(!other_inbox.contains(&inbox_accept));
    assert_eq!(
        send(
            &app,
            "POST",
            &inbox_accept,
            &owner_cookies,
            &format!("csrf_token={csrf}")
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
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
        send(
            &app,
            "POST",
            &inbox_accept,
            &recipient_cookies,
            &accept_form
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    let after_inbox = body(send(&app, "GET", "/me/teams", &recipient, "").await).await;
    assert!(!after_inbox.contains(&inbox_accept));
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
    assert!(notifications
        .list(recipient_id, None, 100)
        .await
        .unwrap()
        .iter()
        .all(|n| n.url != "/me/teams#team-invites"));
    deliver_notices(&notifications).await;
    assert_eq!(
        notifications
            .list(owner_id, None, 100)
            .await
            .unwrap()
            .iter()
            .filter(|n| n.title == "Приглашение принято" && n.url == team_path)
            .count(),
        1
    );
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

    // TEAM-09: same live identity supplies the unified cabinet and metadata CAS.
    let teams = PgTranslationTeams::new(pool.clone());
    let team_id = joined[0].0;
    let owner_digest = user_id(&owner);
    let owner_rows = teams
        .workspace(owner_id, &owner_digest, None)
        .await
        .unwrap();
    let member_rows = teams
        .workspace(recipient_id, &recipient_digest, None)
        .await
        .unwrap();
    assert_eq!(owner_rows.len(), 1);
    assert_eq!(member_rows.len(), 1);
    assert!(owner_rows[0].is_owner);
    assert!(!member_rows[0].is_owner);
    assert_eq!(owner_rows[0].slug, member_rows[0].slug);
    assert_eq!(member_rows[0].joined_on.len(), 10);
    assert!(teams
        .workspace(stranger_id, &user_id(&stranger), None)
        .await
        .unwrap()
        .is_empty());
    assert!(teams
        .workspace(owner_id, &[0; 32], None)
        .await
        .unwrap()
        .is_empty());
    assert!(teams
        .workspace(owner_id, &owner_digest, Some(team_id))
        .await
        .unwrap()
        .is_empty());
    let previous_slug = owner_rows[0].slug.clone();
    let owner_html = body(send(&app, "GET", &team_path, &owner, "").await).await;
    assert!(owner_html.contains(r#"id="team-settings""#));
    assert!(!team_html.contains(r#"id="team-settings""#));
    let before = teams.owned(owner_id, team_id).await.unwrap();
    let expected = before.metadata_revision();
    let settings = format!("{team_path}/settings");
    let metadata = |csrf: &str| {
        format!(
        "action=metadata&expected={expected}&name=Renamed{stamp}&description=New+description&csrf_token={csrf}"
    )
    };
    assert_eq!(
        send(&app, "POST", &settings, &owner, &metadata(&csrf))
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(
            &app,
            "POST",
            &settings,
            &recipient_cookies,
            &metadata(&recipient_token)
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    let saved = send(&app, "POST", &settings, &owner_cookies, &metadata(&csrf)).await;
    assert_eq!(saved.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        saved.headers()[header::LOCATION],
        format!("{team_path}#team-settings")
    );
    let after = teams.owned(owner_id, team_id).await.unwrap();
    assert_eq!(after.name, format!("Renamed{stamp}"));
    assert_eq!(after.description, "New description");
    assert_eq!(after.owner_user_id, owner_id);
    assert_eq!(
        teams.current_slug(owner_id, team_id).await.unwrap(),
        previous_slug
    );
    assert_eq!(
        send(&app, "POST", &settings, &owner_cookies, &metadata(&csrf))
            .await
            .status(),
        StatusCode::CONFLICT
    );
    let new_slug = format!("renamed-{stamp}");
    let slug_form =
        format!("action=slug&expected={previous_slug}&slug={new_slug}&csrf_token={csrf}");
    assert_eq!(
        send(&app, "POST", &settings, &owner_cookies, &slug_form)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    let alias = send(
        &app,
        "GET",
        &format!("/teams/{previous_slug}"),
        &recipient,
        "",
    )
    .await;
    assert_eq!(alias.status(), StatusCode::MOVED_PERMANENTLY);
    assert_eq!(
        alias.headers()[header::LOCATION],
        format!("/teams/{new_slug}")
    );
    assert_eq!(
        send(&app, "GET", &format!("/teams/{previous_slug}"), "", "")
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let updated = body(send(&app, "GET", "/me/teams", &recipient, "").await).await;
    assert!(updated.contains(&format!("Renamed{stamp}")));
    assert!(updated.contains(&format!("href=\"/teams/{new_slug}\"")));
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
        repo.set_applications_enabled(other_id, &xd, team, true)
            .await,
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

    // TEAM-07B: use native HTTP forms for the first admission attempt.
    let slug = teams.current_slug(owner_id, team).await.unwrap();
    let storefront = format!("/teams/{slug}");
    let roster = format!("{storefront}?tab=members");
    let path = format!("/me/teams/{team}/applications");
    let owner_page = send(&app, "GET", &roster, &owner, "").await;
    assert_eq!(owner_page.status(), StatusCode::OK);
    let owner_cookie = cookie(&owner_page, "tor-dev-csrf=");
    let owner_html = body(owner_page).await;
    let owner_csrf = csrf_from_page(&owner_html);
    let owner_cookies = format!("{owner}; {owner_cookie}");
    assert!(owner_html.contains("Закрыть приём"));
    assert!(owner_html.contains("Создать приглашение"));
    let guest_html = body(send(&app, "GET", &storefront, "", "").await).await;
    assert!(guest_html.contains("Войти, чтобы вступить"));
    assert!(!guest_html.contains(&path));
    let applicant_page = send(&app, "GET", &storefront, &applicant, "").await;
    assert_eq!(applicant_page.status(), StatusCode::OK);
    let applicant_cookie = cookie(&applicant_page, "tor-dev-csrf=");
    let applicant_html = body(applicant_page).await;
    let applicant_csrf = csrf_from_page(&applicant_html);
    let applicant_cookies = format!("{applicant}; {applicant_cookie}");
    assert!(applicant_html.contains("Подать заявку"));
    let apply = format!("csrf_token={applicant_csrf}&action=apply");
    assert_eq!(
        send(&app, "POST", &path, &applicant, &apply).await.status(),
        StatusCode::FORBIDDEN
    );
    let applied = send(&app, "POST", &path, &applicant_cookies, &apply).await;
    assert_eq!(applied.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        applied.headers()[header::LOCATION],
        "/me/teams#team-applications"
    );
    let first = repo
        .outgoing_applications(applicant_id, &ad, None)
        .await
        .unwrap()[0]
        .id;
    let notifications = PgNotifications::new(pool.clone());
    deliver_notices(&notifications).await;
    assert_eq!(
        notifications
            .list(owner_id, None, 100)
            .await
            .unwrap()
            .iter()
            .filter(|n| n.title == "Новая заявка в команду")
            .count(),
        1
    );
    let pending = body(send(&app, "GET", &storefront, &applicant, "").await).await;
    assert!(pending.contains("Заявка на рассмотрении"));
    assert!(pending.contains("Отозвать заявку"));
    let owner_queue = body(send(&app, "GET", &roster, &owner, "").await).await;
    assert!(owner_queue.contains(&format!(r#"data-team-application="{first}""#)));
    let outsider_queue = body(send(&app, "GET", &roster, &other, "").await).await;
    assert!(!outsider_queue.contains("data-team-application"));
    let history = body(send(&app, "GET", "/me/teams", &applicant, "").await).await;
    assert!(history.contains(&format!(r#"data-own-application="{first}""#)));
    let other_page = send(&app, "GET", "/me/teams", &other, "").await;
    let other_cookie = cookie(&other_page, "tor-dev-csrf=");
    let other_html = body(other_page).await;
    let other_csrf = csrf_from_page(&other_html);
    let other_cookies = format!("{other}; {other_cookie}");
    assert!(!other_html.contains(&format!(r#"data-own-application="{first}""#)));
    for action in ["approve", "withdraw"] {
        let form = format!("csrf_token={other_csrf}&action={action}&application_id={first}");
        assert_eq!(
            send(&app, "POST", &path, &other_cookies, &form)
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(repo.apply(applicant_id, &ad, team).await.unwrap(), first);
    deliver_notices(&notifications).await;
    assert_eq!(
        notifications
            .list(owner_id, None, 100)
            .await
            .unwrap()
            .iter()
            .filter(|n| n.title == "Новая заявка в команду")
            .count(),
        1
    );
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
    let withdraw = format!("csrf_token={applicant_csrf}&action=withdraw&application_id={first}");
    assert_eq!(
        send(&app, "POST", &path, &applicant_cookies, &withdraw)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        repo.decide_application(owner_id, &od, team, first, true)
            .await,
        Err(TeamError::Conflict)
    );

    assert!(notifications
        .list(owner_id, None, 100)
        .await
        .unwrap()
        .iter()
        .all(|n| n.title != "Новая заявка в команду"));
    let second = repo.apply(applicant_id, &ad, team).await.unwrap();
    assert_ne!(first, second);
    let disable = format!("csrf_token={owner_csrf}&action=disable");
    assert_eq!(
        send(&app, "POST", &path, &owner_cookies, &disable)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    let decline = format!("csrf_token={owner_csrf}&action=decline&application_id={second}");
    assert_eq!(
        send(&app, "POST", &path, &owner_cookies, &decline)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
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
    deliver_notices(&notifications).await;
    assert!(notifications
        .list(applicant_id, None, 100)
        .await
        .unwrap()
        .iter()
        .any(|n| n.title == "Заявка на вступление отклонена"));
    assert!(repo
        .outgoing_applications(other_id, &xd, None)
        .await
        .unwrap()
        .is_empty());

    repo.set_applications_enabled(owner_id, &od, team, true)
        .await
        .unwrap();
    let third = repo.apply(applicant_id, &ad, team).await.unwrap();
    let token = generate_session_token();
    repo.invite(owner_id, team, &applicant_email, &token)
        .await
        .unwrap();
    let approve = format!("csrf_token={owner_csrf}&action=approve&application_id={third}");
    assert_eq!(
        send(&app, "POST", &path, &owner_cookies, &approve)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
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
    let origin = book_creation_fixture::sql(
        &url,
        &format!(
            "SELECT application_id,invite_digest IS NOT NULL FROM translation_team_members
             WHERE team_id={team} AND user_id={applicant_id}"
        ),
    );
    assert_eq!(origin, format!("{third}|f"));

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
    let count = book_creation_fixture::sql(
        &url,
        &format!(
            "SELECT count(*) FROM translation_team_members
             WHERE team_id={race_team} AND user_id={applicant_id}"
        ),
    );
    assert_eq!(count, "1");
    let pending_count = book_creation_fixture::sql(
        &url,
        &format!(
            "SELECT count(*) FROM translation_team_applications
             WHERE team_id={race_team} AND applicant_user_id={applicant_id} AND status='pending'"
        ),
    );
    assert_eq!(pending_count, "0");
    assert_eq!(repo.joined(applicant_id).await.unwrap().len(), 2);
    let book_permissions = book_creation_fixture::sql(
        &url,
        &format!("SELECT count(*) FROM book_members WHERE user_id={applicant_id} AND is_active"),
    );
    assert_eq!(book_permissions, "0");
    accounts.revoke_session(&od).await.unwrap();
    assert_eq!(
        repo.set_applications_enabled(owner_id, &od, team, false)
            .await,
        Err(TeamError::Missing)
    );
}
