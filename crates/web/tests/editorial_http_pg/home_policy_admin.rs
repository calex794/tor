use super::*;

const HOME: &str = "/odmen/promotion/home";

fn replacement(csrf: &str, key: &str, revision: &str, promo: &str) -> String {
    form(&[
        ("csrf_token", csrf.into()),
        ("command_key", key.into()),
        ("expected_revision", revision.into()),
        ("action", "replace".into()),
        ("slots", "20".into()),
        ("editorial_limit", promo.into()),
        ("personalization_percent", "65".into()),
        ("owner_percent", "35".into()),
        ("minimum_organic_slots", "15".into()),
    ])
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn home_policy_native_admin_save_conflict_history_restore_and_csrf() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:") && url.contains("@127.0.0.1:5432/tor_ci"));
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool();
    let accounts = PgAccounts::from_pool(pool.clone());
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let password = hash_password("HomePolicyHttpPassword2026").unwrap();
    let mut users = Vec::new();
    let mut cookies = Vec::new();
    let csrf = generate_session_token();
    for role in ["administrator", "reader"] {
        let token = generate_session_token();
        let user = accounts
            .register_with_session(
                &format!("home-policy-{role}-{stamp}@example.invalid"),
                "Home policy fixture",
                &password,
                &session_token_digest(&token),
                NonZeroU32::new(3600).unwrap(),
            )
            .await
            .unwrap();
        if role == "administrator" {
            pg(
                &url,
                &format!("INSERT INTO account_roles(user_id,role) VALUES({user},'administrator')"),
            );
        }
        users.push(user);
        cookies.push(format!("tor-dev-session={token}; tor-dev-csrf={csrf}"));
    }
    let app = tor_web::router_with_postgres_reading_auth(
        catalog.clone(),
        PgReader::new(pool.clone()),
        accounts,
        false,
        ORIGIN.into(),
    );
    for (cookie, status) in [
        ("", StatusCode::UNAUTHORIZED),
        (cookies[1].as_str(), StatusCode::FORBIDDEN),
    ] {
        for method in ["GET", "POST"] {
            let response = call(&app, method, HOME, cookie, ORIGIN, "broken").await;
            assert_eq!(response.status(), status);
            private(&response);
        }
    }

    let cookie = &cookies[0];
    let response = call(&app, "GET", HOME, cookie, ORIGIN, "").await;
    assert_eq!(response.status(), StatusCode::OK);
    private(&response);
    let initial = html(response).await;
    let revision = hidden(&initial, "expected_revision");
    let key = hidden(&initial, "command_key");
    assert!(initial.contains("data-home-policy-edit"));
    let invalid = replacement(&csrf, &key, &revision, "6");
    assert_eq!(
        call(&app, "POST", HOME, cookie, ORIGIN, &invalid)
            .await
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let body = replacement(&csrf, &key, &revision, "5");
    assert_eq!(
        call(&app, "POST", HOME, cookie, "https://invalid.example", &body)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &app,
            "POST",
            HOME,
            cookie,
            ORIGIN,
            &replacement("bad", &key, &revision, "5")
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    let saved = call(&app, "POST", HOME, cookie, ORIGIN, &body).await;
    assert_eq!(saved.status(), StatusCode::SEE_OTHER);
    private(&saved);
    assert_eq!(saved.headers()[header::LOCATION], HOME);
    let current = html(call(&app, "GET", HOME, cookie, ORIGIN, "").await).await;
    let next = hidden(&current, "expected_revision");
    assert_eq!(
        next.parse::<i64>().unwrap(),
        revision.parse::<i64>().unwrap() + 1
    );
    assert!(current.contains(&format!("data-home-policy-revision=\"{revision}\"")));
    assert!(current.contains("Книг: 20 · Продвижение: 5"));
    let stale = replacement(&csrf, &generate_session_token(), &revision, "5");
    let conflict = call(&app, "POST", HOME, cookie, ORIGIN, &stale).await;
    assert_eq!(conflict.status(), StatusCode::CONFLICT);
    private(&conflict);
    assert!(html(conflict).await.contains("Настройки изменились"));

    let restore = form(&[
        ("csrf_token", csrf.clone()),
        ("command_key", generate_session_token()),
        ("expected_revision", next.clone()),
        ("action", "restore".into()),
        ("restore_revision", revision.clone()),
    ]);
    assert_eq!(
        call(&app, "POST", HOME, cookie, ORIGIN, &restore)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    let restored = html(call(&app, "GET", HOME, cookie, ORIGIN, "").await).await;
    assert!(restored.contains(&format!("Восстановление ревизии №{revision}")));
    assert_eq!(
        hidden(&restored, "expected_revision")
            .parse::<i64>()
            .unwrap(),
        next.parse::<i64>().unwrap() + 1
    );
    pg(
        &url,
        &format!(
            "UPDATE account_roles SET is_active=false WHERE user_id={} AND role='administrator'",
            users[0]
        ),
    );
    for method in ["GET", "POST"] {
        assert_eq!(
            call(&app, method, HOME, cookie, ORIGIN, &restore)
                .await
                .status(),
            StatusCode::FORBIDDEN
        );
    }
    pg(
        &url,
        &format!(
            "DELETE FROM account_roles WHERE user_id={}; DELETE FROM users WHERE id IN ({},{})",
            users[0], users[0], users[1]
        ),
    );
}
