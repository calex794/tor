use super::*;
use tor_books::repositories::book_members::PgBookMembers;
use tor_contracts::access::BookRole;

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn s030_translator_invitation_requires_recipient_and_current_owner() {
    let url = database();
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool();
    let accounts = PgAccounts::from_pool(pool.clone());
    let id = stamp();
    let hash = hash_password(PASSWORD).unwrap();
    let name = format!("Translator{id}");
    let (owner, owner_token) = user(
        &accounts,
        &format!("owner-{id}@example.invalid"),
        &format!("Owner{id}"),
        &hash,
    )
    .await;
    let (target, target_token) = user(
        &accounts,
        &format!("translator-{id}@example.invalid"),
        &name,
        &hash,
    )
    .await;
    let book: i64 = pg(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:s030:{id}:invite','ru','Invite','draft',{owner},'basic') RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let members = PgBookMembers::new(pool.clone());
    let app = tor_web::router_with_postgres_reading_auth(
        catalog,
        PgReader::new(pool),
        accounts,
        false,
        ORIGIN.to_owned(),
    );
    for query in [&name, &target.to_string()] {
        let found = members
            .translator_candidates(owner, book, query)
            .await
            .unwrap();
        assert_eq!(found, vec![(target, name.clone())]);
    }
    let path = format!("/me/books/{book}/settings/ownership");
    let session = format!("tor-dev-session={owner_token}");
    let reply = send(&app, "GET", &path, &session, ORIGIN, "").await;
    let auth = format!("{session}; {}", csrf_cookie(&reply));
    let html = text(reply).await;
    let csrf = csrf_from(&html);
    let form = format!("action=invite&epoch=1&recipient={target}&csrf_token={csrf}");
    assert_eq!(
        send(&app, "POST", &path, &session, ORIGIN, &form)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    for status in [StatusCode::SEE_OTHER, StatusCode::CONFLICT] {
        assert_eq!(
            send(&app, "POST", &path, &auth, ORIGIN, &form)
                .await
                .status(),
            status
        );
    }
    assert_eq!(members.active_role(target, book).await.unwrap(), None);
    let inbox = members.translator_inbox(target).await.unwrap();
    let invitation = inbox[0].0;
    assert_eq!(inbox, vec![(invitation, book, owner)]);
    assert!(members
        .decide_translator(owner, book, invitation, true)
        .await
        .is_err());
    members
        .cancel_translator(owner, book, invitation)
        .await
        .unwrap();
    assert!(members
        .decide_translator(target, book, invitation, true)
        .await
        .is_err());
    assert!(members
        .invite_translator(owner, book, target, 2)
        .await
        .is_err());
    members
        .invite_translator(owner, book, target, 1)
        .await
        .unwrap();
    let invitation = members.translator_inbox(target).await.unwrap()[0].0;
    let session = format!("tor-dev-session={target_token}");
    let reply = send(&app, "GET", "/notifications", &session, ORIGIN, "").await;
    assert_eq!(reply.status(), StatusCode::OK);
    let auth = format!("{session}; {}", csrf_cookie(&reply));
    let html = text(reply).await;
    assert!(html.contains(&format!(r#"name="invitation" value="{invitation}""#)));
    let csrf = csrf_from(&html);
    let form = format!("action=accept&invitation={invitation}&csrf_token={csrf}");
    pg(
        &url,
        &format!("UPDATE books SET admin_hold=TRUE WHERE id={book}"),
    );
    assert_eq!(
        send(&app, "POST", &path, &auth, ORIGIN, &form)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    pg(
        &url,
        &format!("UPDATE books SET admin_hold=FALSE WHERE id={book}"),
    );
    pg(
        &url,
        &format!("UPDATE books SET visibility_status='blocked' WHERE id={book}"),
    );
    assert!(members.translator_inbox(target).await.unwrap().is_empty());
    assert_eq!(
        send(&app, "POST", &path, &auth, ORIGIN, &form)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(members.active_role(target, book).await.unwrap(), None);
    pg(
        &url,
        &format!("UPDATE books SET visibility_status='hidden' WHERE id={book}"),
    );
    for status in [StatusCode::SEE_OTHER, StatusCode::NOT_FOUND] {
        assert_eq!(
            send(&app, "POST", &path, &auth, ORIGIN, &form)
                .await
                .status(),
            status
        );
    }
    assert_eq!(
        members.active_role(target, book).await.unwrap(),
        Some(BookRole::Translator)
    );
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT share_percent FROM revenue_share_assignments
                 WHERE book_id={book} AND revision=1 AND user_id={owner}"
            )
        ),
        "100"
    );
}
