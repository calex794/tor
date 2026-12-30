//! S026 / TEAM-04C1: independent moderated artwork, no Book entitlement writes.
use super::{book_creation_fixture, signup, ORIGIN};
use std::time::{SystemTime, UNIX_EPOCH};
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, session_token_digest},
};
use tor_books::repositories::{
    translation_team_media::{PgTeamMedia, TeamMediaKind, TeamMediaUpload},
    translation_team_publication::PgTeamPublication,
    translation_teams::{PgTranslationTeams, TeamError},
    PgCatalog,
};
use tor_reading::repositories::PgReader;

#[tokio::test]
#[ignore = "requires disposable, migrated PostgreSQL tor_ci"]
async fn s026_team_media_reservation_review_and_replacement() {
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
    let a = signup(&app, &format!("team-art-owner-{stamp}@example.invalid")).await;
    let b = signup(&app, &format!("team-art-reviewer-{stamp}@example.invalid")).await;
    let digest = |cookie: &str| session_token_digest(cookie.split_once('=').unwrap().1);
    let da = digest(&a);
    let db = digest(&b);
    let owner = accounts.active_session_user(&da).await.unwrap().unwrap();
    let reviewer = accounts.active_session_user(&db).await.unwrap().unwrap();
    let team = PgTranslationTeams::new(pool.clone())
        .create(owner, &format!("Team media {stamp}"), "")
        .await
        .unwrap()
        .id;
    let repo = PgTeamMedia::new(pool.clone());
    let publication = PgTeamPublication::new(pool.clone());
    let cover = TeamMediaKind::Cover;
    let banner = TeamMediaKind::Banner;
    let nonce = generate_session_token();
    let upload = TeamMediaUpload {
        nonce: &nonce,
        sha256: [7; 32],
        size_bytes: 4096,
    };
    assert_eq!(
        repo.check_upload(reviewer, &db, team).await,
        Err(TeamError::Missing)
    );
    assert_eq!(
        repo.reserve(reviewer, &db, team, cover, &upload).await,
        Err(TeamError::Missing)
    );
    let first = repo
        .reserve(owner, &da, team, cover, &upload)
        .await
        .unwrap();
    assert_eq!(
        repo.reserve(owner, &da, team, cover, &upload).await,
        Err(TeamError::Conflict)
    );
    let wide = repo
        .reserve(owner, &da, team, banner, &upload)
        .await
        .unwrap();
    assert_ne!(first.storage_key, wide.storage_key);
    assert!(repo.public_current(team).await.unwrap().is_empty());
    assert_eq!(repo.owner_current(owner, &da, team).await.unwrap().len(), 2);
    assert_eq!(
        repo.owner_current(reviewer, &db, team).await,
        Err(TeamError::Missing)
    );
    repo.finish_upload(owner, &da, team, first.id, true)
        .await
        .unwrap();
    repo.finish_upload(owner, &da, team, wide.id, false)
        .await
        .unwrap();
    assert_eq!(
        repo.review(&db, first.id, true, "").await,
        Err(TeamError::Missing)
    );
    // Both accounts are moderators: even a privileged owner cannot self-review.
    book_creation_fixture::sql(
        &url,
        &format!(
            "INSERT INTO account_roles(user_id,role,is_active)
             VALUES({owner},'moderator',TRUE),({reviewer},'moderator',TRUE)
             ON CONFLICT (user_id,role) DO UPDATE SET is_active=TRUE
             RETURNING user_id"
        ),
    );
    assert_eq!(
        repo.review(&da, first.id, true, "").await,
        Err(TeamError::Missing)
    );
    assert_eq!(
        repo.review(&db, wide.id, true, "").await,
        Err(TeamError::Conflict)
    );
    repo.review(&db, first.id, true, "").await.unwrap();
    assert!(repo.public_current(team).await.unwrap().is_empty());
    publication
        .set_team_public(owner, &da, team, true)
        .await
        .unwrap();
    assert_eq!(repo.public_current(team).await.unwrap()[0].id, first.id);

    let second_nonce = generate_session_token();
    let replacement = TeamMediaUpload {
        nonce: &second_nonce,
        ..upload
    };
    let second = repo
        .reserve(owner, &da, team, cover, &replacement)
        .await
        .unwrap();
    repo.finish_upload(owner, &da, team, second.id, true)
        .await
        .unwrap();
    assert_eq!(repo.public_current(team).await.unwrap()[0].id, first.id);
    assert_eq!(
        repo.review(&db, second.id, false, "").await,
        Err(TeamError::Invalid)
    );
    repo.review(&db, second.id, false, "Rejected test image")
        .await
        .unwrap();
    assert_eq!(repo.public_current(team).await.unwrap()[0].id, first.id);

    let third_nonce = generate_session_token();
    let third_upload = TeamMediaUpload {
        nonce: &third_nonce,
        ..replacement
    };
    let third = repo
        .reserve(owner, &da, team, cover, &third_upload)
        .await
        .unwrap();
    repo.finish_upload(owner, &da, team, third.id, true)
        .await
        .unwrap();
    repo.review(&db, third.id, true, "").await.unwrap();
    assert_eq!(repo.public_current(team).await.unwrap()[0].id, third.id);
    assert_eq!(
        book_creation_fixture::sql(
            &url,
            &format!(
                "SELECT status FROM translation_team_media_candidates WHERE id={}",
                first.id
            ),
        ),
        "superseded"
    );
    publication
        .set_team_public(owner, &da, team, false)
        .await
        .unwrap();
    assert!(repo.public_current(team).await.unwrap().is_empty());
    accounts.revoke_session(&da).await.unwrap();
    assert_eq!(
        repo.check_upload(owner, &da, team).await,
        Err(TeamError::Missing)
    );
}

#[path = "s026_team_media_transport.rs"]
mod transport;
