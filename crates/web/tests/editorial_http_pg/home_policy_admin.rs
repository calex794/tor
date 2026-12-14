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
    if !isolated_env::configured_child_ready(
        "home_policy_admin::home_policy_native_admin_save_conflict_history_restore_and_csrf",
        &[
            ("TOR_HOME_POLICY_ENABLED", "1"),
            ("TOR_EDITORIAL_PROMOTION_ENABLED", "1"),
            ("TOR_DAY_POPULARITY_ENABLED", "0"),
            ("TOR_HOME_DISCOVERY_ENABLED", "0"),
            ("TOR_RISING_SHELF_ENABLED", "0"),
        ],
        &[],
    ) {
        return;
    }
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
    // Enough eligible books to fill both the normal shelves and the configured
    // mixed strip. No reader history or observation is fabricated.
    let prefix = format!("ci:home-policy:{stamp}:");
    pg(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,access_level)
             SELECT '{prefix}'||n,'ru','Home policy fixture '||n,'public','basic'
             FROM generate_series(1,100) n"
        ),
    );
    let promoted = pg(
        &url,
        &format!("SELECT id FROM books WHERE source_identity='{prefix}1'"),
    );
    let dates=pg(&url,"SELECT to_char((now()-interval '1 minute') AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')||'|'||to_char((now()+interval '1 hour') AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')");
    let (start, end) = dates.split_once('|').unwrap();
    for slot in ["home_promo_strip", "home_featured"] {
        let campaign_page = html(call(&app, "GET", PAGE, cookie, ORIGIN, "").await).await;
        let create = form(&[
            ("csrf_token", csrf.clone()),
            ("command_key", hidden(&campaign_page, "command_key")),
            ("action", "create".into()),
            ("expected_revision", "0".into()),
            ("book_id", promoted.clone()),
            ("slot", slot.into()),
            ("starts_at", start.into()),
            ("ends_at", end.into()),
            ("priority", "100".into()),
        ]);
        let response = call(&app, "POST", PAGE, cookie, ORIGIN, &create).await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        let campaign: i64 = response.headers()[header::LOCATION]
            .to_str()
            .unwrap()
            .split("?changed=")
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        let response = call(
            &app,
            "POST",
            PAGE,
            cookie,
            ORIGIN,
            &state_form(&csrf, campaign, 1, "activate"),
        )
        .await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
    }
    let original_slots: usize = pg(
        &url,
        "SELECT slots FROM home_policy_revisions ORDER BY revision DESC LIMIT 1",
    )
    .parse()
    .unwrap();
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

    let live = html(call(&app, "GET", "/", "", ORIGIN, "").await).await;
    assert_eq!(live.matches("tor-promo-strip__card").count(), 20);
    assert!((1..=5).contains(&live.matches("data-editorial-campaign=").count()));

    // Live settings must fail closed under storage contention, not revive
    // the default cap or hold up the catalogue. Recover on the same router.
    {
        let _locked =
            locked_storage::LockedStorage::acquire(&url, locked_storage::LockTable::Policy);
        for _ in 0..3 {
            let started = Instant::now();
            let response = call(&app, "GET", "/", "", ORIGIN, "").await;
            assert_eq!(response.status(), StatusCode::OK);
            let page = html(response).await;
            assert!(!page.contains("data-promo-strip"));
            assert!(!page.contains("data-editorial-campaign="));
            assert!(page.contains("Home policy fixture"));
            assert!(
                started.elapsed() < Duration::from_secs(2),
                "policy storage contention took {:?}",
                started.elapsed()
            );
        }
    }
    let recovered = html(call(&app, "GET", "/", "", ORIGIN, "").await).await;
    assert_eq!(recovered.matches("tor-promo-strip__card").count(), 20);
    assert!((1..=5).contains(&recovered.matches("data-editorial-campaign=").count()));

    let zero = form(&[
        ("csrf_token", csrf.clone()),
        ("command_key", generate_session_token()),
        ("expected_revision", next.clone()),
        ("action", "replace".into()),
        ("slots", "10".into()),
        ("editorial_limit", "0".into()),
        ("personalization_percent", "0".into()),
        ("owner_percent", "30".into()),
        ("minimum_organic_slots", "10".into()),
    ]);
    assert_eq!(
        call(&app, "POST", HOME, cookie, ORIGIN, &zero)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    let zero_page = html(call(&app, "GET", "/", "", ORIGIN, "").await).await;
    assert_eq!(zero_page.matches("tor-promo-strip__card").count(), 10);
    assert!(!zero_page.contains("data-editorial-campaign="));
    let zero_revision = (next.parse::<i64>().unwrap() + 1).to_string();
    let restore = form(&[
        ("csrf_token", csrf.clone()),
        ("command_key", generate_session_token()),
        ("expected_revision", zero_revision.clone()),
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
        zero_revision.parse::<i64>().unwrap() + 1
    );
    let restored_home = html(call(&app, "GET", "/", "", ORIGIN, "").await).await;
    assert_eq!(
        restored_home.matches("tor-promo-strip__card").count(),
        original_slots
    );
    pg(
        &url,
        &format!("DELETE FROM books WHERE source_identity LIKE '{prefix}%'"),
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
