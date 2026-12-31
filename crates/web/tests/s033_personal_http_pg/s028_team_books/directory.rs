//! TEAM-08 assertions against the real linked-book fixtures.
use super::{body, send, StatusCode, TeamDirectoryQuery, TeamDirectorySort, TeamError};
use tor_books::repositories::translation_team_publication::PgTeamPublication;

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
