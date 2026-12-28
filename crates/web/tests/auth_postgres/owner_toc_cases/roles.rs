//! Hold the current owner-only group boundary for live collaborator sessions.
use super::*;
use tor_books::repositories::book_members::PgBookMembers;
use tor_contracts::access::BookRole;

pub(super) async fn verify_owner_only_group_surface(
    app: &Router,
    accounts: &PgAccounts,
    book: i64,
    owner: i64,
    draft_number: i32,
    draft_id: i64,
) {
    let email = format!("book08-toc-collaborator-{book}@example.invalid");
    let register = send(app, request("GET", "/register", "", "", ORIGIN)).await;
    assert_eq!(register.status(), StatusCode::OK);
    let csrf_cookie = cookie(&register, "tor-dev-csrf=");
    let register_html = body_of(register).await;
    let csrf = csrf_token(&register_html);
    let form = format!(
        "email={}&display_name=Book08Reader&password=LongSecurePassword2026&confirm_password=LongSecurePassword2026&csrf_token={csrf}",
        email.replace('@', "%40")
    );
    let response = send(
        app,
        request("POST", "/register", &form, &csrf_cookie, ORIGIN),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let session = cookie(&response, "tor-dev-session=");
    let user = accounts.find_user(&email).await.unwrap().unwrap().id;
    let members = PgBookMembers::new(accounts.pool().clone());
    let path = format!("/books/{book}");
    let author_route =
        format!("/me/books/{book}/settings/chapter-order?toc_chapter={draft_number}");
    let reader = format!("/reader/{draft_id}");
    for role in [None, Some(BookRole::Translator), Some(BookRole::Moderator)] {
        match role {
            None => (),
            Some(BookRole::Translator) => members
                .add_collaborator(owner, book, user, BookRole::Translator)
                .await
                .unwrap(),
            Some(BookRole::Moderator) => members
                .change_collaborator_role(owner, book, user, BookRole::Moderator)
                .await
                .unwrap(),
            Some(BookRole::Owner) => unreachable!("fixture never grants ownership"),
        }
        assert_eq!(members.active_role(user, book).await.unwrap(), role);
        let response = send(app, request("GET", &path, "", &session, ORIGIN)).await;
        assert_eq!(response.status(), StatusCode::OK, "shared page: {role:?}");
        let html = body_of(response).await;
        assert!(!html.contains("OWNER_TOC_DRAFT"));
        assert!(!html.contains("OWNER_TOC_SCHEDULE"));
        assert!(!html.contains("owner-toc-selection"));
        assert!(!html.contains("Действия с группой глав"));
        for url in [&author_route, &reader] {
            let response = send(app, request("GET", url, "", &session, ORIGIN)).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{role:?} {url}");
            assert!(!body_of(response).await.contains("OWNER_TOC_PRIVATE_BODY"));
        }
    }
    members
        .revoke_collaborator(owner, book, user)
        .await
        .unwrap();
    println!("BOOK_08_SHARED_TOC_OWNER_ONLY_GROUP_BOUNDARY_OK");
}
