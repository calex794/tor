//! E-08 administrator mail route ACL and immutable audit, disposable tor_ci only.
use super::{call, pg, text, ORIGIN};
use axum::http::{header, StatusCode};
use std::{
    num::NonZeroU32,
    time::{SystemTime, UNIX_EPOCH},
};
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, hash_password, session_token_digest},
};
use tor_books::repositories::PgCatalog;
use tor_reading::repositories::PgReader;
use tor_social::{repositories::mail::PgMail, services::MailService};

#[tokio::test]
#[ignore = "requires isolated TEST_DATABASE_URL ending /tor_ci"]
async fn e_08_admin_mail_html_requires_live_role_and_audits() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.ends_with("/tor_ci"));
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool().clone();
    let accounts = PgAccounts::from_pool(pool.clone());
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let hash = hash_password("AdminMailTestingPassword2026").unwrap();
    let mut users = Vec::new();
    let mut cookies = Vec::new();
    for i in 0..3 {
        let session = generate_session_token();
        let csrf = generate_session_token();
        let id = accounts
            .register_with_session(
                &format!("admin-mail-http-{nonce}-{i}@example.invalid"),
                &format!("Admin mail reader {i}"),
                &hash,
                &session_token_digest(&session),
                NonZeroU32::new(3600).unwrap(),
            )
            .await
            .unwrap();
        users.push(id);
        cookies.push(format!("tor-dev-session={session}; tor-dev-csrf={csrf}"));
    }
    let mail = MailService::new(PgMail::new(pool.clone()));
    let id = mail.start(users[1], users[2]).await.unwrap();
    mail.send(
        users[1],
        id,
        "Strictly <img src=x onerror=alert(1)>",
        &format!("{:043}", 880),
    )
    .await
    .unwrap();
    let app = tor_web::router_with_postgres_reading_auth(
        catalog,
        PgReader::new(pool),
        accounts,
        false,
        ORIGIN.to_owned(),
    );
    let mailbox = format!("/odmen/mail/users/{}", users[1]);
    let detail = format!("/odmen/mail/{id}");
    for path in ["/odmen/mail", &mailbox, &detail] {
        assert_eq!(
            call(&app, "GET", path, "", "", &[]).await.status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            call(&app, "GET", path, &cookies[1], "", &[]).await.status(),
            StatusCode::NOT_FOUND
        );
    }
    pg(
        &url,
        &format!(
            "INSERT INTO account_roles(user_id,role,is_active) VALUES({},'administrator',TRUE)",
            users[0]
        ),
    )
    .await;
    let response = call(&app, "GET", "/odmen/mail?q=Admin", &cookies[0], "", &[]).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert!(response.headers()["content-security-policy"]
        .to_str()
        .unwrap()
        .contains("script-src 'none'"));
    let html = text(response).await;
    assert!(html.contains("Admin mail reader 1"));
    assert!(html.contains(&mailbox));
    assert!(!html.contains("example.invalid"));
    let response = call(&app, "GET", &mailbox, &cookies[0], "", &[]).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = text(response).await;
    assert!(html.contains(&detail));
    assert!(html.contains("Диалоги пользователя</h1>"));
    assert!(html.contains(&format!("Пользователь №{}", users[1])));
    assert!(html.contains(r#"href="/odmen/mail">К списку пользователей</a>"#));
    assert!(html.contains("Доступ регистрируется в журнале аудита."));
    let response = call(&app, "GET", &detail, &cookies[0], "", &[]).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = text(response).await;
    assert!(html.contains("Личная переписка</h1>"));
    assert!(html.contains(&format!("Диалог №{id}")));
    assert!(html.contains(r#"href="/odmen/mail">К списку пользователей</a>"#));
    assert!(html.contains("Доступ регистрируется в журнале аудита."));
    assert!(html.contains("Strictly &lt;img src=x onerror=alert(1)&gt;"));
    assert!(!html.contains("<img src=x onerror=alert(1)>"));
    assert_eq!(
        call(&app, "GET", "/odmen/mail?before=0", &cookies[0], "", &[])
            .await
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let audit = format!(
        "SELECT count(*) FROM social_mail_admin_access_audit WHERE admin_user_id={}",
        users[0]
    );
    assert_eq!(pg(&url, &audit).await, "3");
    let expected_audit = if super::enot_visual_fixture::capture(
        &app,
        &cookies[0],
        &[
            ("/odmen/mail/users/{user_id}", &mailbox),
            ("/odmen/mail/{id}", &detail),
        ],
    )
    .await
    {
        "5"
    } else {
        "3"
    };
    assert_eq!(pg(&url, &audit).await, expected_audit);

    let account = format!("/odmen/users?user_id={}&tab=messages", users[1]);
    let conversation = format!("{account}&conversation={id}");
    let other = format!(
        "/odmen/users?user_id={}&tab=messages&conversation={id}",
        users[0]
    );
    for route in [&account, &conversation] {
        assert_eq!(
            call(&app, "GET", route, "", "", &[]).await.status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            call(&app, "GET", route, &cookies[1], "", &[])
                .await
                .status(),
            StatusCode::FORBIDDEN
        );
    }
    let response = call(&app, "GET", &account, &cookies[0], "", &[]).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = text(response).await;
    assert!(html.contains("admin-user-tabs"));
    assert!(html.contains(&format!(r#"data-conversation-id="{id}""#)));
    assert!(html.contains("Admin mail reader 2"));
    assert!(!html.contains("Strictly &lt;img"));
    let response = call(&app, "GET", &conversation, &cookies[0], "", &[]).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let html = text(response).await;
    assert!(html.contains("К диалогам пользователя"));
    assert!(html.contains("Strictly &lt;img src=x onerror=alert(1)&gt;"));
    assert!(!html.contains("<img src=x onerror=alert(1)>"));
    assert!(!html.contains("example.invalid"));
    let direct_audit = format!(
        "SELECT count(*) FROM social_mail_admin_access_audit WHERE admin_user_id={}
         AND action='read_direct_conversation' AND conversation_id={id}",
        users[0]
    );
    let before_denied = pg(&url, &direct_audit).await;
    assert_eq!(
        call(&app, "GET", &other, &cookies[0], "", &[])
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(pg(&url, &direct_audit).await, before_denied);
    let invalid = format!("{account}&message_before=1");
    assert_eq!(
        call(&app, "GET", &invalid, &cookies[0], "", &[])
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );

    // Each admitted account-card request also records the bounded registry
    // metadata read. Wrong-account history records no successful message read.
    let expected_audit = (expected_audit.parse::<i64>().unwrap() + 5).to_string();
    assert_eq!(pg(&url, &audit).await, expected_audit);
    pg(
        &url,
        &format!(
            "UPDATE account_roles SET is_active=FALSE WHERE user_id={} AND role='administrator'",
            users[0]
        ),
    )
    .await;
    assert_eq!(
        call(&app, "GET", &conversation, &cookies[0], "", &[])
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(&app, "GET", &detail, &cookies[0], "", &[])
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    pg(
        &url,
        &format!(
            "UPDATE account_roles SET is_active=TRUE WHERE user_id={} AND role='administrator'",
            users[0]
        ),
    )
    .await;
    pg(
        &url,
        &format!(
            "UPDATE sessions SET revoked_at=now() WHERE user_id={}",
            users[0]
        ),
    )
    .await;
    assert_eq!(
        call(&app, "GET", &detail, &cookies[0], "", &[])
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(pg(&url, &audit).await, expected_audit);

    // This disposable CI database is shared with the later A-04/A-05 role
    // regression. Do not leave a second active administrator behind: that
    // would make the "last administrator cannot resign" assertion invalid.
    // Keep the append-only mail access audit, and revoke only this fixture's
    // test role after testing both role and session revocation.
    pg(
        &url,
        &format!(
            "UPDATE account_roles SET is_active=FALSE WHERE user_id={} AND role='administrator'",
            users[0]
        ),
    )
    .await;
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM account_roles
                 WHERE user_id={} AND role='administrator' AND is_active",
                users[0]
            )
        )
        .await,
        "0",
        "HTTP fixture must not leak an administrator into other CI suites"
    );
    assert_eq!(pg(&url, &audit).await, expected_audit);
}
