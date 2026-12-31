//! S028 Team Book link and member removal HTTP coverage on disposable PostgreSQL.
use super::book_creation_fixture;
use super::{body, cookie, csrf_from_page, send, signup, ORIGIN};
use axum::http::{header, StatusCode};
use std::time::{SystemTime, UNIX_EPOCH};
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, session_token_digest},
};
use tor_books::{
    repositories::{
        book_members::PgBookMembers,
        postgres::PgAuthoring,
        translation_team_invites::PgTeamInvites,
        translation_team_publication::{
            TeamBookSort, TeamDirectoryQuery, TeamDirectorySort, TeamStorefrontQuery,
        },
        translation_teams::TeamError,
        PgCatalog,
    },
    services::authoring::new_book,
};
use tor_contracts::access::BookRole;
use tor_reading::repositories::PgReader;

#[tokio::test]
#[ignore = "isolated, migrated PostgreSQL tor_ci"]
async fn s028_team_book_association_requires_two_owners_and_member_removal_never_grants_book_access(
) {
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated test database");
    assert!(
        url.ends_with("/tor_ci"),
        "never write outside disposable PG"
    );
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool();
    let accounts = PgAccounts::from_pool(pool.clone());
    let lookup = accounts.clone();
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
    let owner = signup(&app, &format!("s028-owner-{stamp}@example.invalid")).await;
    let member_email = format!("s028-member-{stamp}@example.invalid");
    let member = signup(&app, &member_email).await;
    let outsider = signup(&app, &format!("s028-outsider-{stamp}@example.invalid")).await;
    let id = |session: &str| session_token_digest(session.split_once('=').unwrap().1);
    let owner_id = lookup
        .active_session_user(&id(&owner))
        .await
        .unwrap()
        .unwrap();
    let member_id = lookup
        .active_session_user(&id(&member))
        .await
        .unwrap()
        .unwrap();
    // The outsider has creation permission but not membership in the team:
    // keep the independent team authorization denial under test.
    let outsider_id = lookup
        .active_session_user(&id(&outsider))
        .await
        .unwrap()
        .unwrap();
    let owner_start = send(&app, "GET", "/me/teams", &owner, "").await;
    let owner_csrf_cookie = cookie(&owner_start, "tor-dev-csrf=");
    let csrf = csrf_from_page(&body(owner_start).await);
    let owner_cookies = format!("{owner}; {owner_csrf_cookie}");
    let created = send(
        &app,
        "POST",
        "/me/teams",
        &owner_cookies,
        &format!("name=TeamBooks{stamp}&csrf_token={csrf}"),
    )
    .await;
    assert_eq!(created.status(), StatusCode::SEE_OTHER);
    let team_path = created.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .to_owned();
    let team_id = team_path
        .rsplit('/')
        .next()
        .unwrap()
        .parse::<i64>()
        .unwrap();
    for actor in [owner_id, member_id, outsider_id] {
        assert_eq!(
            book_creation_fixture::sql(
                &url,
                &format!("UPDATE users SET can_create_books=true WHERE id={actor} RETURNING id"),
            ),
            actor.to_string()
        );
    }
    let authoring = PgAuthoring::new(pool.clone());
    let owner_book = new_book(
        &format!("s028:owner:{stamp}"),
        "ru",
        &format!("Owner Book {stamp}"),
        &generate_session_token(),
    )
    .unwrap();
    let owner_book_id = authoring
        .create_owned_book(owner_id, &owner_book)
        .await
        .unwrap();
    let member_book = new_book(
        &format!("s028:member:{stamp}"),
        "ru",
        &format!("Member Book {stamp}"),
        &generate_session_token(),
    )
    .unwrap();
    let member_book_id = authoring
        .create_owned_book(member_id, &member_book)
        .await
        .unwrap();
    let book_members = PgBookMembers::new(pool.clone());
    assert_eq!(
        book_members
            .active_role(owner_id, owner_book_id)
            .await
            .unwrap(),
        Some(BookRole::Owner)
    );
    assert_eq!(
        book_members
            .active_role(member_id, owner_book_id)
            .await
            .unwrap(),
        None
    );
    let token = generate_session_token();
    let invites = PgTeamInvites::new(pool.clone());
    invites
        .invite(owner_id, team_id, &member_email, &token)
        .await
        .unwrap();
    invites.decide(member_id, &token, true).await.unwrap();

    // The creation form must persist the team association and cadence together.
    let draft_page = send(&app, "GET", "/me/books/new", &member, "").await;
    assert_eq!(draft_page.status(), StatusCode::OK);
    let draft_cookie = cookie(&draft_page, "tor-dev-csrf=");
    let draft_html = body(draft_page).await;
    assert!(draft_html.contains(&format!("value=\"{team_id}\"")));
    assert!(draft_html.contains(&format!("TeamBooks{stamp}")));
    let draft_command = generate_session_token();
    let draft_csrf = csrf_from_page(&draft_html);
    let draft_cookies = format!("{member}; {draft_cookie}");
    let form = format!(
        "title=TeamDraft{stamp}&target_language=ru&team_id={team_id}&schedule_enabled=on&schedule_count=5&schedule_days=1&schedule_time=06%3A00&command_key={draft_command}&csrf_token={draft_csrf}"
    );
    let created_draft = send(&app, "POST", "/me/books", &draft_cookies, &form).await;
    assert_eq!(created_draft.status(), StatusCode::SEE_OTHER);
    let draft_path = created_draft.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .to_owned();
    let replay = send(&app, "POST", "/me/books", &draft_cookies, &form).await;
    assert_eq!(replay.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        replay.headers()[header::LOCATION].to_str().unwrap(),
        draft_path
    );
    let changed = form.replace("schedule_count=5", "schedule_count=4");
    assert_eq!(
        send(&app, "POST", "/me/books", &draft_cookies, &changed)
            .await
            .status(),
        StatusCode::CONFLICT
    );
    let schedule_path = format!("{draft_path}/settings/delayed-publication");
    let schedule = send(&app, "GET", &schedule_path, &member, "").await;
    assert_eq!(schedule.status(), StatusCode::OK);
    let schedule_cookie = cookie(&schedule, "tor-dev-csrf=");
    let schedule_html = body(schedule).await;
    assert!(schedule_html.contains("06:00, 06:00, 06:00, 06:00, 06:00"));
    assert!(schedule_html.contains("name=\"enabled\" value=\"on\" checked"));
    assert_eq!(
        send(&app, "GET", &schedule_path, &owner, "").await.status(),
        StatusCode::NOT_FOUND
    );
    let schedule_csrf = csrf_from_page(&schedule_html);
    let schedule_cookies = format!("{member}; {schedule_cookie}");
    assert!(schedule_html.contains("name=\"expected_revision\" value=\"1\""));
    let disable_form = format!(
        "expected_revision=1&interval_days=1&publication_times=06%3A00&csrf_token={schedule_csrf}"
    );
    assert_eq!(
        send(
            &app,
            "POST",
            &schedule_path,
            &schedule_cookies,
            &disable_form
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    let outsider_page = send(&app, "GET", "/me/books/new", &outsider, "").await;
    let outsider_cookie = cookie(&outsider_page, "tor-dev-csrf=");
    let outsider_html = body(outsider_page).await;
    assert!(!outsider_html.contains(&format!("TeamBooks{stamp}")));
    let outsider_command = generate_session_token();
    let outsider_csrf = csrf_from_page(&outsider_html);
    let outsider_cookies = format!("{outsider}; {outsider_cookie}");
    let forged = format!(
        "title=ForgedTeamDraft{stamp}&target_language=ru&team_id={team_id}&command_key={outsider_command}&csrf_token={outsider_csrf}"
    );
    assert_eq!(
        send(&app, "POST", "/me/books", &outsider_cookies, &forged)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert!(!body(send(&app, "GET", "/me/books", &outsider, "").await)
        .await
        .contains(&format!("ForgedTeamDraft{stamp}")));

    let book_path = format!("{team_path}/books");
    assert_eq!(
        send(&app, "GET", &book_path, &outsider, "").await.status(),
        StatusCode::NOT_FOUND
    );
    let member_page = send(&app, "GET", &book_path, &member, "").await;
    assert_eq!(member_page.status(), StatusCode::OK);
    let member_cookie = cookie(&member_page, "tor-dev-csrf=");
    let member_token = csrf_from_page(&body(member_page).await);
    let member_cookies = format!("{member}; {member_cookie}");
    let foreign_form = format!("book_id={owner_book_id}&csrf_token={member_token}");
    assert_eq!(
        send(&app, "POST", &book_path, &member_cookies, &foreign_form)
            .await
            .status(),
        StatusCode::NOT_FOUND,
        "Team membership cannot attach a Book owned by someone else"
    );
    let own_form = format!("book_id={member_book_id}&csrf_token={member_token}");
    assert_eq!(
        send(&app, "POST", &book_path, &member, &own_form)
            .await
            .status(),
        StatusCode::FORBIDDEN,
        "CSRF cookie required"
    );
    assert_eq!(
        send(&app, "POST", &book_path, &member_cookies, &own_form)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    let owner_form = format!("book_id={owner_book_id}&csrf_token={csrf}");
    assert_eq!(
        send(&app, "POST", &book_path, &owner_cookies, &owner_form)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        send(&app, "POST", &book_path, &owner_cookies, &owner_form)
            .await
            .status(),
        StatusCode::CONFLICT
    );
    let member_view = body(send(&app, "GET", &book_path, &member, "").await).await;
    assert!(member_view.contains(&format!("Owner Book {stamp}")));
    assert!(member_view.contains(&format!("Member Book {stamp}")));
    assert!(member_view.contains(&format!("TeamDraft{stamp}")));
    // The real public shelf must never treat an attached draft as public.
    let rec = tor_recommendations::repositories::PgRecommendations::new(pool.clone());
    let hidden_shelves = rec.book_page_shelves(None, owner_book_id).await.unwrap();
    assert!(hidden_shelves.team.is_empty());
    assert!(hidden_shelves.creator_top.is_empty());

    // Isolated fixture: publish only the two linked books for this read-model
    // proof, leaving the team's third book private. Never bypass registration
    // approval: an independent site moderator must approve both pending books.
    let fixture_sql = |sql: &str| {
        let output = std::process::Command::new("psql")
            .args([
                "-X",
                "-v",
                "ON_ERROR_STOP=1",
                "--dbname",
                &url,
                "--command",
                sql,
            ])
            .output()
            .expect("disposable PostgreSQL fixture");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    let set_visibility = |visibility: &str, status: &str| {
        fixture_sql(&format!(
            "UPDATE books SET visibility='{visibility}',visibility_status='{status}' WHERE id IN ({owner_book_id},{member_book_id})"
        ));
    };
    set_visibility("public", "pending_moderation");
    assert!(rec
        .book_page_shelves(None, owner_book_id)
        .await
        .unwrap()
        .team
        .is_empty());
    let reviewer = signup(&app, &format!("s028-reviewer-{stamp}@example.invalid")).await;
    let reviewer_digest = id(&reviewer);
    let reviewer_id = lookup
        .active_session_user(&reviewer_digest)
        .await
        .unwrap()
        .unwrap();
    fixture_sql(&format!(
        "INSERT INTO account_roles(user_id,role,is_active) VALUES({reviewer_id},'moderator',true)"
    ));
    for book_id in [owner_book_id, member_book_id] {
        let candidates = lookup
            .moderation_registration_queue_filtered(
                &reviewer_digest,
                None,
                Some(&book_id.to_string()),
            )
            .await
            .unwrap();
        let candidate = candidates
            .iter()
            .find(|candidate| candidate.book_id == book_id)
            .expect("pending registration");
        assert!(candidate.can_review);
        lookup
            .moderate_book_registration(
                &reviewer_digest,
                book_id,
                candidate.revision,
                "approve",
                "",
            )
            .await
            .unwrap();
    }
    let public_shelves = rec.book_page_shelves(None, owner_book_id).await.unwrap();
    assert_eq!(
        public_shelves
            .team
            .iter()
            .map(|card| card.id)
            .collect::<Vec<_>>(),
        vec![member_book_id]
    );
    // Existing unnamed S028 shelves keep their reviewed behavior; the new
    // named public profile attribution requires two separate permissions.
    fixture_sql(&format!(
        "UPDATE users SET display_name=CASE WHEN id={owner_id} THEN 'TeamOwner{stamp}' ELSE 'TeamMember{stamp}' END WHERE id IN ({owner_id},{member_id})"
    ));
    let owner_profile = format!("/users/TeamOwner{stamp}");
    let member_profile = format!("/users/TeamMember{stamp}");
    let team_marker = format!("data-public-team=\"{team_id}\"");
    let book_marker = format!("data-public-team-project=\"{member_book_id}\"");
    let publish_path = format!("{team_path}/publication");
    let hidden = body(send(&app, "GET", &owner_profile, "", "").await).await;
    assert!(!hidden.contains(&team_marker));
    let publish_team = format!("csrf_token={csrf}&action=team_public");
    assert_eq!(
        send(&app, "POST", &publish_path, &owner, &publish_team)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(
            &app,
            "POST",
            &publish_path,
            &member_cookies,
            &format!("csrf_token={member_token}&action=team_public")
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(&app, "POST", &publish_path, &owner_cookies, &publish_team)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    // A published Team without named public projects remains directly
    // accessible, but must not be discoverable in the global directory.
    let directory_path = format!("/teams?search=TeamBooks{stamp}");
    let directory_marker = format!(r#"data-directory-team="{team_id}""#);
    let no_projects = send(&app, "GET", &directory_path, "", "").await;
    assert_eq!(no_projects.status(), StatusCode::OK);
    assert_eq!(no_projects.headers()[header::CACHE_CONTROL], "no-store");
    assert!(!body(no_projects).await.contains(&directory_marker));
    let named = body(send(&app, "GET", &owner_profile, "", "").await).await;
    assert!(named.contains(&team_marker));
    assert!(!named.contains(&book_marker));
    let hidden_member = body(send(&app, "GET", &member_profile, "", "").await).await;
    assert!(!hidden_member.contains(&team_marker));
    assert_eq!(
        send(
            &app,
            "POST",
            &publish_path,
            &owner_cookies,
            &format!("csrf_token={csrf}&action=credit_public&book_id={member_book_id}")
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    let credit = format!("csrf_token={member_token}&action=credit_public&book_id={member_book_id}");
    assert_eq!(
        send(&app, "POST", &publish_path, &member_cookies, &credit)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    for path in [&owner_profile, &member_profile] {
        let public = body(send(&app, "GET", path, "", "").await).await;
        assert!(public.contains(&team_marker));
        assert!(public.contains(&book_marker));
        assert!(!public.contains(&format!("TeamDraft{stamp}")));
    }
    // Roster visibility is independent of book placement and named credit.
    let visibility =
        tor_books::repositories::translation_team_publication::PgTeamPublication::new(pool.clone());
    let query = TeamStorefrontQuery {
        search: "",
        sort: TeamBookSort::Recent,
        offset: 0,
        limit: 1,
    };
    let storefront = |query| visibility.public_storefront(team_id, None, query);
    let initial = storefront(query).await.unwrap();
    assert_eq!(initial.public_books, 1, "only named, consented projects");
    assert_eq!(initial.public_members, 0);
    assert_eq!(initial.books[0].id, member_book_id);
    fixture_sql(&format!(
        "INSERT INTO book_likes(user_id,book_id) VALUES
         ({outsider_id},{member_book_id}),({owner_id},{owner_book_id}),
         ({member_id},{owner_book_id}) ON CONFLICT DO NOTHING"
    ));
    visibility
        .set_book_credit(owner_id, &id(&owner), team_id, owner_book_id, true)
        .await
        .unwrap();
    let first = storefront(TeamStorefrontQuery {
        sort: TeamBookSort::Likes,
        ..query
    })
    .await
    .unwrap();
    assert_eq!(first.public_books, 2);
    assert_eq!(first.public_likes, 3);
    assert_eq!(first.matching_books, 2);
    assert_eq!(first.books.len(), 1);
    assert_eq!(first.books[0].id, owner_book_id);
    assert_eq!(first.books[0].likes, 2);
    let directory_search = format!("TeamBooks{stamp}");
    let directory_query = TeamDirectoryQuery {
        search: &directory_search,
        sort: TeamDirectorySort::Daily,
        page: 1,
    };
    let daily = visibility
        .public_directory(None, directory_query)
        .await
        .unwrap();
    assert_eq!(daily.len(), 1);
    assert_eq!(daily[0].id, team_id);
    assert_eq!(daily[0].public_books, 2);
    assert_eq!(daily[0].public_likes, 3);
    assert_eq!(daily[0].public_members, 0);
    assert_eq!(daily[0].previews.len(), 2);
    assert_eq!(
        visibility
            .public_directory(None, directory_query)
            .await
            .unwrap(),
        daily
    );
    for sort in [
        TeamDirectorySort::Books,
        TeamDirectorySort::Likes,
        TeamDirectorySort::Members,
        TeamDirectorySort::Recent,
        TeamDirectorySort::Name,
    ] {
        assert_eq!(
            visibility
                .public_directory(
                    None,
                    TeamDirectoryQuery {
                        sort,
                        ..directory_query
                    }
                )
                .await
                .unwrap(),
            daily
        );
    }
    assert!(visibility
        .public_directory(
            None,
            TeamDirectoryQuery {
                page: 2,
                ..directory_query
            }
        )
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        visibility
            .public_directory(
                None,
                TeamDirectoryQuery {
                    page: 0,
                    ..directory_query
                }
            )
            .await,
        Err(TeamError::Invalid)
    );
    for view in ["grid", "table"] {
        let path = format!("{directory_path}&view={view}");
        let directory = body(send(&app, "GET", &path, "", "").await).await;
        assert!(directory.contains(&directory_marker));
        assert!(directory.contains(&format!(r#"data-team-directory-view="{view}""#)));
        assert!(directory.contains(&format!(r#"data-team-preview-book="{owner_book_id}""#)));
        assert!(directory.contains(&format!(r#"data-team-preview-book="{member_book_id}""#)));
        assert!(!directory.contains(&format!("TeamDraft{stamp}")));
    }
    assert_eq!(
        send(&app, "GET", "/teams?sort=unknown", "", "")
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let second = storefront(TeamStorefrontQuery {
        sort: TeamBookSort::Likes,
        offset: 1,
        ..query
    })
    .await
    .unwrap();
    assert_eq!(second.public_likes, 3);
    assert_eq!(second.books[0].id, member_book_id);
    let search = storefront(TeamStorefrontQuery {
        search: "member book",
        sort: TeamBookSort::Title,
        ..query
    })
    .await
    .unwrap();
    assert_eq!(search.public_books, 2);
    assert_eq!(search.matching_books, 1);
    assert_eq!(search.books[0].id, member_book_id);
    let empty = storefront(TeamStorefrontQuery { offset: 2, ..query })
        .await
        .unwrap();
    assert_eq!(empty.public_books, 2);
    assert!(empty.books.is_empty());
    assert_eq!(
        storefront(TeamStorefrontQuery {
            limit: 101,
            ..query
        })
        .await,
        Err(TeamError::Invalid)
    );

    assert_eq!(visibility.public_member_count(team_id).await.unwrap(), 0);
    let roster_service = tor_books::services::translation_teams::TeamMembershipService::new(
        tor_books::repositories::translation_team_books::PgTeamBooks::new(pool.clone()),
    );
    let slug = tor_books::repositories::translation_teams::PgTranslationTeams::new(pool.clone())
        .current_slug(owner_id, team_id)
        .await
        .unwrap();
    let roster_path = format!("/teams/{slug}?tab=members");
    let owner_roster = body(send(&app, "GET", &roster_path, &owner, "").await).await;
    assert!(owner_roster.contains(&format!(r#"data-managed-member="{owner_id}""#)));
    assert!(owner_roster.contains(&format!(r#"data-managed-member="{member_id}""#)));
    assert!(owner_roster.contains("Показать всех"));
    assert!(owner_roster.contains("Скрыть всех"));
    assert!(!owner_roster.contains(&format!("{team_path}/members/{owner_id}/remove")));
    let guest_roster = body(send(&app, "GET", &roster_path, "", "").await).await;
    assert!(!guest_roster.contains("data-managed-member"));
    assert!(!guest_roster.contains("Показать всех"));
    let member_roster = body(send(&app, "GET", &roster_path, &member, "").await).await;
    assert!(!member_roster.contains("data-managed-member"));
    assert!(member_roster.contains("Покинуть команду"));
    assert_eq!(
        roster_service
            .managed_roster(member_id, &id(&member), team_id, 0, 25)
            .await,
        Err(TeamError::Missing)
    );
    let first = roster_service
        .managed_roster(owner_id, &id(&owner), team_id, 0, 1)
        .await
        .unwrap();
    let second = roster_service
        .managed_roster(owner_id, &id(&owner), team_id, first[0].user_id, 1)
        .await
        .unwrap();
    assert_eq!(second.len(), 1);
    assert_ne!(first[0].user_id, second[0].user_id);
    assert_eq!(
        send(
            &app,
            "POST",
            &publish_path,
            &member_cookies,
            &format!("csrf_token={member_token}&action=members_public")
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    for (action, count) in [("members_public", 2), ("members_private", 0)] {
        assert_eq!(
            send(
                &app,
                "POST",
                &publish_path,
                &owner_cookies,
                &format!("csrf_token={csrf}&action={action}")
            )
            .await
            .status(),
            StatusCode::SEE_OTHER
        );
        assert_eq!(
            visibility.public_member_count(team_id).await.unwrap(),
            count
        );
        let roster = visibility.public_members(team_id, 0, 100).await.unwrap();
        assert_eq!(roster.len(), count as usize);
        let page = storefront(query).await.unwrap();
        assert_eq!(page.public_members, count);
        assert_eq!(page.public_books, 2);
        assert_eq!(page.public_likes, 3);
    }
    assert_eq!(
        send(
            &app,
            "POST",
            &publish_path,
            &owner_cookies,
            &format!("csrf_token={csrf}&action=member_public&member_id={member_id}")
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    let roster = visibility.public_members(team_id, 0, 100).await.unwrap();
    assert_eq!(roster.len(), 1);
    assert_eq!(roster[0].user_id, member_id);
    assert!(!roster[0].is_owner);
    assert_eq!(
        send(
            &app,
            "POST",
            &publish_path,
            &owner_cookies,
            &format!("csrf_token={csrf}&action=member_private&member_id={member_id}")
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(visibility.public_member_count(team_id).await.unwrap(), 0);
    assert_eq!(
        rec.book_page_shelves(None, owner_book_id)
            .await
            .unwrap()
            .team
            .iter()
            .map(|card| card.id)
            .collect::<Vec<_>>(),
        vec![member_book_id],
        "hidden roster members may still promote their Books"
    );

    assert_eq!(
        send(
            &app,
            "POST",
            &publish_path,
            &owner_cookies,
            &format!("csrf_token={csrf}&action=book_hide&book_id={member_book_id}")
        )
        .await
        .status(),
        StatusCode::NOT_FOUND,
        "Team ownership alone cannot modify another owner's Book placement"
    );
    for (action, shown) in [("book_hide", false), ("book_show", true)] {
        assert_eq!(
            send(
                &app,
                "POST",
                &publish_path,
                &member_cookies,
                &format!("csrf_token={member_token}&action={action}&book_id={member_book_id}")
            )
            .await
            .status(),
            StatusCode::SEE_OTHER
        );
        let shelf = rec.book_page_shelves(None, owner_book_id).await.unwrap();
        assert_eq!(
            shelf.team.iter().any(|card| card.id == member_book_id),
            shown
        );
        let profile = body(send(&app, "GET", &member_profile, "", "").await).await;
        assert_eq!(profile.contains(&book_marker), shown);
        let page = storefront(query).await.unwrap();
        assert_eq!(page.public_books, if shown { 2 } else { 1 });
        assert_eq!(page.public_likes, if shown { 3 } else { 2 });
        assert_eq!(page.public_members, 0);
        let private_team = body(send(&app, "GET", &book_path, &member, "").await).await;
        assert!(private_team.contains(&format!("Member Book {stamp}")));
    }
    assert_eq!(
        book_members
            .active_role(member_id, member_book_id)
            .await
            .unwrap(),
        Some(BookRole::Owner)
    );
    fixture_sql(&format!(
        "UPDATE books SET access_level='adult' WHERE id={member_book_id}"
    ));
    let restricted = body(send(&app, "GET", &member_profile, "", "").await).await;
    assert!(!restricted.contains(&team_marker));
    assert!(!restricted.contains(&book_marker));
    let restricted_page = storefront(query).await.unwrap();
    assert_eq!(restricted_page.public_books, 1);
    assert_eq!(restricted_page.public_likes, 2);
    let guest_directory = visibility
        .public_directory(None, directory_query)
        .await
        .unwrap();
    assert_eq!(guest_directory[0].public_books, 1);
    assert_eq!(guest_directory[0].public_likes, 2);
    assert_eq!(guest_directory[0].previews[0].0, owner_book_id);
    fixture_sql(&format!(
        "UPDATE users SET adult_enabled=true WHERE id={member_id}"
    ));
    let adult_page = visibility
        .public_storefront(team_id, Some(&id(&member)), query)
        .await
        .unwrap();
    assert_eq!(adult_page.public_books, 2);
    assert_eq!(adult_page.public_likes, 3);
    let adult_directory = visibility
        .public_directory(Some(&id(&member)), directory_query)
        .await
        .unwrap();
    assert_eq!(adult_directory[0].public_books, 2);
    assert_eq!(adult_directory[0].public_likes, 3);
    fixture_sql(&format!(
        "UPDATE books SET access_level='basic' WHERE id={member_book_id}"
    ));
    assert_eq!(
        send(
            &app,
            "POST",
            &publish_path,
            &owner_cookies,
            &format!("csrf_token={csrf}&action=team_private")
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    assert!(visibility
        .public_directory(None, directory_query)
        .await
        .unwrap()
        .is_empty());
    let hidden = body(send(&app, "GET", &member_profile, "", "").await).await;
    assert!(!hidden.contains(&team_marker));
    assert_eq!(storefront(query).await, Err(TeamError::Missing));
    assert_eq!(
        send(&app, "POST", &publish_path, &owner_cookies, &publish_team)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    let remove_book = format!("{book_path}/{member_book_id}/remove");
    assert_eq!(
        send(
            &app,
            "POST",
            &remove_book,
            &member_cookies,
            &format!("csrf_token={member_token}")
        )
        .await
        .status(),
        StatusCode::NOT_FOUND,
        "member cannot remove associated book"
    );
    assert_eq!(
        send(
            &app,
            "POST",
            &remove_book,
            &owner_cookies,
            &format!("csrf_token={csrf}")
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    assert!(!body(send(&app, "GET", &book_path, &owner, "").await)
        .await
        .contains(&format!("Member Book {stamp}")));
    assert!(rec
        .book_page_shelves(None, owner_book_id)
        .await
        .unwrap()
        .team
        .is_empty());
    let detached = body(send(&app, "GET", &member_profile, "", "").await).await;
    assert!(!detached.contains(&team_marker));
    assert!(!detached.contains(&book_marker));
    let detached_page = storefront(query).await.unwrap();
    assert_eq!(detached_page.public_books, 1);
    assert_eq!(detached_page.public_likes, 2);
    // Restore nonpublic visibility while retaining the immutable real approval.
    set_visibility("draft", "active");

    // TEAM-06: withdrawal and owner exclusion share the unlink transaction.
    let books = tor_books::repositories::translation_team_books::PgTeamBooks::new(pool.clone());
    books
        .attach(member_id, team_id, member_book_id)
        .await
        .unwrap();
    let leave = format!("{team_path}/leave");
    let leave_form = format!("csrf_token={member_token}&confirm=true");
    assert_eq!(
        send(&app, "POST", &leave, &member, &leave_form)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(
            &app,
            "POST",
            &leave,
            &owner_cookies,
            &format!("csrf_token={csrf}&confirm=true"),
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(
            &app,
            "POST",
            &leave,
            &member_cookies,
            &format!("csrf_token={member_token}&confirm=false"),
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    let left = send(&app, "POST", &leave, &member_cookies, &leave_form).await;
    assert_eq!(left.status(), StatusCode::SEE_OTHER);
    assert_eq!(left.headers()[header::LOCATION], "/me/teams");
    assert_eq!(
        send(&app, "POST", &leave, &member_cookies, &leave_form)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        book_creation_fixture::sql(
            &url,
            &format!(
                "SELECT count(*) FROM translation_team_books tb JOIN books b ON b.id=tb.book_id
                 WHERE tb.team_id={team_id} AND tb.is_active AND b.owner_user_id={member_id}"
            )
        ),
        "0"
    );
    assert_eq!(
        book_members
            .active_role(member_id, member_book_id)
            .await
            .unwrap(),
        Some(BookRole::Owner)
    );
    assert_eq!(
        send(&app, "GET", &book_path, &member, "").await.status(),
        StatusCode::NOT_FOUND
    );
    // Replaying the historical accepted invite cannot rejoin.
    invites.decide(member_id, &token, true).await.unwrap();
    assert!(invites.joined(member_id).await.unwrap().is_empty());
    let rejoin = generate_session_token();
    invites
        .invite(owner_id, team_id, &member_email, &rejoin)
        .await
        .unwrap();
    invites.decide(member_id, &rejoin, true).await.unwrap();
    books
        .attach(member_id, team_id, member_book_id)
        .await
        .unwrap();

    assert_eq!(
        send(
            &app,
            "POST",
            &format!("{team_path}/members/{member_id}/remove"),
            &member_cookies,
            &format!("csrf_token={member_token}")
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(
            &app,
            "POST",
            &format!("{team_path}/members/{member_id}/remove"),
            &owner_cookies,
            &format!("csrf_token={csrf}")
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        send(&app, "GET", &book_path, &member, "").await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        book_creation_fixture::sql(
            &url,
            &format!(
                "SELECT count(*) FROM translation_team_books tb JOIN books b ON b.id=tb.book_id
                 WHERE tb.team_id={team_id} AND tb.is_active AND b.owner_user_id={member_id}"
            )
        ),
        "0",
        "owner exclusion also unlinks all of the participant's Books"
    );
    assert_eq!(
        book_members
            .active_role(owner_id, owner_book_id)
            .await
            .unwrap(),
        Some(BookRole::Owner)
    );
    assert_eq!(
        book_members
            .active_role(member_id, member_book_id)
            .await
            .unwrap(),
        Some(BookRole::Owner)
    );
    assert_eq!(
        book_members
            .active_role(member_id, owner_book_id)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        send(&app, "GET", &book_path, "", "").await.status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        send(&app, "GET", &book_path, &owner, "").await.headers()[header::CACHE_CONTROL],
        "no-store"
    );
}
