//! TEAM-08 assertions against the real linked-book fixtures.
use super::{body, send, StatusCode, TeamDirectoryQuery, TeamDirectorySort, TeamError};
use tor_books::repositories::{
    translation_team_invites::PgTeamInvites, translation_team_publication::PgTeamPublication,
};

pub(super) async fn check(
    app: &axum::Router,
    visibility: &PgTeamPublication,
    directory_query: TeamDirectoryQuery<'_>,
    team_id: i64,
    owner_book_id: i64,
    member_book_id: i64,
    stamp: u128,
) {
    let directory_path = format!("/teams?search=TeamBooks{stamp}");
    let directory_marker = format!(r#"data-directory-team="{team_id}""#);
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
        let directory = body(send(app, "GET", &path, "", "").await).await;
        assert!(directory.contains(&directory_marker));
        assert!(directory.contains(&format!(r#"data-team-directory-view="{view}""#)));
        assert!(directory.contains(&format!(r#"data-team-preview-book="{owner_book_id}""#)));
        assert!(directory.contains(&format!(r#"data-team-preview-book="{member_book_id}""#)));
        assert!(!directory.contains(&format!("TeamDraft{stamp}")));
    }
    assert_eq!(
        send(app, "GET", "/teams?sort=unknown", "", "")
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn check_recruitment(
    app: &axum::Router,
    visibility: &PgTeamPublication,
    invites: &PgTeamInvites,
    query: TeamDirectoryQuery<'_>,
    team: i64,
    owner: (i64, &[u8; 32], &str),
    member: (&[u8; 32], &str),
    outsider: (i64, &[u8; 32], &str),
) {
    let path = format!("/teams?search={}", query.search);
    let initial = visibility.public_directory(None, query).await.unwrap();
    assert!(!initial[0].can_apply);
    invites
        .set_applications_enabled(owner.0, owner.1, team, true)
        .await
        .unwrap();
    for session in ["", outsider.2] {
        let html = body(send(app, "GET", &path, session, "").await).await;
        assert!(html.contains("Вступить в команду"));
        assert!(html.contains("#team-recruitment"));
    }
    for (digest, session) in [(owner.1, owner.2), member] {
        let rows = visibility
            .public_directory(Some(digest), query)
            .await
            .unwrap();
        assert!(!rows[0].can_apply);
        let html = body(send(app, "GET", &path, session, "").await).await;
        assert!(!html.contains("Вступить в команду"));
    }
    let application = invites.apply(outsider.0, outsider.1, team).await.unwrap();
    let pending = body(send(app, "GET", &path, outsider.2, "").await).await;
    assert!(pending.contains("Заявка на рассмотрении"));
    assert!(!pending.contains("Вступить в команду"));
    invites
        .set_applications_enabled(owner.0, owner.1, team, false)
        .await
        .unwrap();
    let closed = body(send(app, "GET", &path, "", "").await).await;
    assert!(!closed.contains("Вступить в команду"));
    let pending = body(send(app, "GET", &path, outsider.2, "").await).await;
    assert!(pending.contains("Заявка на рассмотрении"));
    invites
        .withdraw_application(outsider.0, outsider.1, team, application)
        .await
        .unwrap();
}
