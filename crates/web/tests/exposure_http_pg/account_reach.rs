//! Exercise the real compact HTML middleware, session authority and worker
//! against an installed disposable database. No client-supplied identity.
use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use sha2::{Digest, Sha256};
use tor_recommendations::{
    domain::flow_engine::{
        audience::AccountReachKey,
        witness::{Key, Keyring, Tag},
    },
    repositories::exposure::PgFlowEngine,
};

fn home(runtime: Runtime, book_id: i64) -> Router {
    let get = move |axum::Extension(issuer): axum::Extension<Arc<dyn ObservationIssuer>>| async move {
        let proof = issuer
            .issue(CardObservation {
                book_id,
                surface: ExposureSurface::Home,
                editorial: None,
            })
            .unwrap();
        axum::response::Html(format!(
            r#"<html><head></head><body><article data-flow-proof="{proof}"></article></body></html>"#
        ))
    };
    runtime.attach(Router::new().route("/", axum::routing::get(get)))
}

async fn issue(app: &Router, cookie: &str) -> Tag {
    let page = send(app, "GET", "/", cookie, ORIGIN, "").await;
    assert_eq!(page.status(), StatusCode::OK);
    assert_eq!(page.headers()[header::CACHE_CONTROL], "no-store");
    let html = text(page).await;
    assert!(!html.contains("reach_binding") && !html.contains("reach_claim"));
    assert!(!html.contains("data-flow-proof="));
    let marker = html
        .split_once("<meta name=\"tor-flow-page\" content=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    URL_SAFE_NO_PAD.decode(marker).unwrap().try_into().unwrap()
}

async fn view(app: &Router, cookie: &str, tag: Tag, sequence: u8) -> StatusCode {
    let mut bytes = vec![1, 1, sequence, 0];
    bytes.extend_from_slice(&tag);
    bytes.extend_from_slice(&[1, 1, 0, 188, 232, 3, 0]);
    app.clone()
        .oneshot(
            Request::post(API)
                .header(header::ORIGIN, ORIGIN)
                .header(header::COOKIE, cookie)
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .header("x-tor-observation", "1")
                .body(Body::from(bytes))
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
}

fn page_id(tag: Tag) -> String {
    format!("decode('{}','hex')", hex::encode(Sha256::digest(tag)))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn live_session_change_logout_replay_restart_and_erasure() {
    let f = Fixture::new().await;
    let owner = std::env::var("MIGRATOR_URL").unwrap();
    assert!(owner.starts_with("postgresql://tor_migrator:"));
    assert!(owner.ends_with(&format!(
        "@127.0.0.1:{}/tor_ci",
        std::env::var("FLOW_TEST_PG_PORT").unwrap_or_else(|_| "5432".into())
    )));
    let catalog = PgCatalog::connect(&f.url).await.unwrap();
    let accounts = PgAccounts::from_pool(catalog.pool());
    let token = generate_session_token();
    let ttl = NonZeroU32::new(3600).unwrap();
    accounts
        .insert_session(f.actor, &session_token_digest(&token), ttl)
        .await
        .unwrap();
    let device = format!("tor-dev-session={token}");
    let other = generate_session_token();
    let other_id = accounts
        .register_with_session(
            &format!("reach-{}@tor-ci.example", f.actor),
            "Other account",
            "$argon2id$test",
            &session_token_digest(&other),
            ttl,
        )
        .await
        .unwrap();
    let switched = format!("tor-dev-session={other}");
    let setup = || {
        f.runtime
            .clone()
            .with_compact_engine(Keyring::new(Key::new(1, [5; 32]).unwrap(), None).unwrap())
            .with_account_reach(AccountReachKey::new(7, [9; 32]).unwrap())
    };
    assert_eq!(sql(&f.url, "SELECT count(*) FROM flow_reach_policy"), "0");
    let off = home(setup().await, f.book);
    let unbound = issue(&off, &f.cookie).await;
    sql(&owner, "INSERT INTO flow_reach_policy(singleton,enabled,keep_days,min_accounts,max_bytes,valid_from_ms,invalidate_on_delete)
                 VALUES(true,true,7,2,100000000,0,true)");
    let app = home(setup().await, f.book);
    let same = issue(&app, &f.cookie).await;
    let second = issue(&app, &device).await;
    let change = issue(&app, &f.cookie).await;
    let guest = issue(&app, "").await;
    let logout = issue(&app, &f.cookie).await;
    let revoked = issue(&app, &device).await;
    let pages = [unbound, same, second, change, guest, logout, revoked];
    let ids = pages.map(page_id).join(",");
    assert_eq!(
        sql(
            &f.url,
            &format!("SELECT count(reach_binding) FROM flow_engine_pages WHERE digest IN ({ids})")
        ),
        "5"
    );
    tokio::time::sleep(Duration::from_millis(1050)).await;
    let ok = StatusCode::NO_CONTENT;
    assert_eq!(view(&app, &f.cookie, unbound, 1).await, ok);
    assert_eq!(view(&app, &device, same, 1).await, ok);
    assert_eq!(view(&app, &switched, same, 1).await, ok);
    assert_eq!(view(&app, &f.cookie, second, 1).await, ok);
    assert_eq!(view(&app, &switched, change, 1).await, ok);
    assert_eq!(view(&app, &f.cookie, change, 1).await, ok);
    assert_eq!(view(&app, &f.cookie, change, 2).await, ok);
    assert_eq!(view(&app, &f.cookie, guest, 1).await, ok);
    assert_eq!(view(&app, "", logout, 1).await, ok);
    accounts
        .revoke_session(&session_token_digest(&token))
        .await
        .unwrap();
    assert_eq!(view(&app, &device, revoked, 1).await, StatusCode::FORBIDDEN);
    let mut bad = same;
    bad[0] ^= 1;
    assert_ne!(view(&app, &f.cookie, bad, 1).await, ok);
    // The later matching receipt for 'change' must not reclaim a first view.
    assert_eq!(
        sql(
            &f.url,
            &format!("SELECT count(reach_claim) FROM flow_engine_receipts WHERE page IN ({ids})")
        ),
        "3"
    );
    let restarted = PgFlowEngine::new(catalog.pool());
    assert!(!restarted.reach_enabled());
    for _ in 0..16 {
        if !restarted.project_batch().await.unwrap() {
            break;
        }
    }
    assert_eq!(
        sql(
            &f.url,
            &format!(
                "SELECT sum(views) FROM flow_engine_hourly WHERE book_id={}",
                f.book
            )
        ),
        "6"
    );
    assert_eq!(
        sql(
            &f.url,
            &format!("SELECT count(reach_claim) FROM flow_engine_receipts WHERE page IN ({ids})")
        ),
        "0"
    );
    assert_eq!(
        sql(
            &f.url,
            &format!(
                "SELECT covered_views FROM flow_reach_coverage WHERE scope={}",
                f.book
            )
        ),
        "2"
    );
    assert_eq!(
        sql(
            &f.url,
            "SELECT count(*) FROM flow_reach_sketch WHERE octet_length(bytes)=15"
        ),
        "2"
    );
    assert_eq!(view(&app, &f.cookie, same, 1).await, ok);
    assert!(!restarted.project_batch().await.unwrap());
    assert_eq!(
        sql(
            &f.url,
            "SELECT covered_views FROM flow_reach_coverage WHERE scope=0"
        ),
        "2"
    );
    let site = format!("{REPORT}?view=account-reach&days=7");
    let book = format!("{site}&book={}", f.book);
    private(
        &send(&app, "GET", &site, "", ORIGIN, "").await,
        StatusCode::UNAUTHORIZED,
    );
    private(
        &send(&app, "GET", &book, &f.cookie, ORIGIN, "").await,
        StatusCode::FORBIDDEN,
    );
    sql(
        &f.url,
        &format!(
            "INSERT INTO account_roles(user_id,role) VALUES({},'administrator')",
            f.actor
        ),
    );
    for path in [&site, &book] {
        let page = send(&app, "GET", path, &f.cookie, ORIGIN, "").await;
        private(&page, StatusCode::OK);
        let html = text(page).await;
        assert!(html.contains("reach-unknown"));
        assert!(!html.contains("reach_binding") && !html.contains("reach_claim"));
        assert_eq!(html.contains("Подтверждённое чтение"), path == &book);
    }
    for query in ["days=91", "book=0", "source=editorial", "reader=12"] {
        let url = format!("{REPORT}?view=account-reach&{query}");
        private(
            &send(&app, "GET", &url, &f.cookie, ORIGIN, "").await,
            StatusCode::BAD_REQUEST,
        );
    }
    sql(&owner, "UPDATE flow_reach_policy SET enabled=false");
    let disabled = PgFlowEngine::new(catalog.pool())
        .with_account_reach(AccountReachKey::new(7, [9; 32]).unwrap());
    disabled.refresh_reach().await.unwrap();
    assert!(!disabled.reach_enabled());
    sql(&f.url, &format!("DELETE FROM users WHERE id={other_id}"));
    let invalidated = restarted.account_reach_report(7, None).await.unwrap();
    assert_eq!(invalidated.days_available, 0);
    assert_eq!(invalidated.accounts, None);
    assert_eq!(invalidated.views, 6);
    assert_eq!(restarted.prune_reach().await.unwrap(), 2);
    assert_eq!(sql(&f.url, "SELECT count(*) FROM flow_reach_sketch"), "0");
    sql(&f.url, &format!(
        "BEGIN;
         UPDATE flow_engine_capacity c SET live_cards=c.live_cards-x.n FROM
           (SELECT shard,sum(cards)::bigint n FROM flow_engine_pages WHERE digest IN ({ids}) GROUP BY shard) x
           WHERE c.shard=x.shard;
         DELETE FROM flow_engine_receipts WHERE page IN ({ids});
         DELETE FROM flow_engine_pages WHERE digest IN ({ids});
         DELETE FROM flow_engine_hourly WHERE book_id={}; COMMIT",f.book
    ));
    sql(&owner, "DELETE FROM flow_reach_policy");
    f.cleanup().await;
}
