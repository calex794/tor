//! S060 / F-13: real publishing, event cursor, SSR evidence, administrator
//! CAS and recovery. Configuration is private to the disposable test child.
use super::{
    guest_prefix_outbox::{fixture, publish},
    pg, ORIGIN,
};
use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    Router,
};
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, session_token_digest},
};
use tor_books::repositories::postgres::PgAuthoring;
use tor_reading::repositories::PgReader;
use tor_search::{
    domain::{indexnow::IndexNowScope, seo::SeoMode, seo_urls::TrustedSeoOrigin},
    repositories::seo_rollout::SeoSwitch,
    PgSearch,
};
use tor_web::seo_http::{chapter_batch, chapter_delivery::prepare_pg, chapter_page::prepare_page};
use tower::ServiceExt;

const FIRST: i64 = 810000001;
const SECOND: i64 = 810000002;
const CONTROL: &str = "/api/v1/odmen/seo-generations";

async fn control(
    app: &Router,
    token: &str,
    action: &str,
    revision: i64,
    valid: bool,
) -> (StatusCode, String) {
    let csrf = generate_session_token();
    let mut request = Request::builder()
        .uri(format!("{CONTROL}{action}"))
        .header(header::ORIGIN, ORIGIN)
        .header(
            header::COOKIE,
            format!("tor-dev-session={token}; tor-dev-csrf={csrf}"),
        );
    if !action.is_empty() {
        request = request.method("POST");
    }
    if valid {
        request = request.header("x-csrf-token", csrf);
    }
    if revision >= 0 {
        request = request.header(header::IF_MATCH, format!("\"{revision}\""));
    }
    let result = app
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let code = result.status();
    assert_eq!(result.headers()[header::CACHE_CONTROL], "no-store");
    let bytes = to_bytes(result.into_body(), 8192).await.unwrap();
    (code, String::from_utf8(bytes.to_vec()).unwrap())
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn f_13_publication_priority_and_s060_rollback() {
    if std::env::var("TOR_TEST_SEO_SWITCH").as_deref() != Ok("1") {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "seo_rollout::f_13_publication_priority_and_s060_rollback",
                "--exact",
                "--ignored",
                "--nocapture",
            ])
            .env("TOR_TEST_SEO_SWITCH", "1")
            .env("TOR_SEO_MODE", "prepare-chapters")
            .env_remove("TOR_SEO_HTTP_READY")
            .env_remove("TOR_CHAPTER_SEO_HTTP_READY")
            .env_remove("TOR_CHAPTER_SEO_WORKER_ENABLED")
            .env("TOR_CHAPTER_SEO_RENDER_GENERATION", SECOND.to_string())
            .env("TOR_PUBLIC_ORIGIN", "https://pandaolate.ru")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let (url, catalog, owner, book) = fixture().await;
    let pool = catalog.pool();
    let author = PgAuthoring::new(pool.clone());
    let search = PgSearch::new(pool.clone());
    let reader = PgReader::new(pool.clone());
    let origin = TrustedSeoOrigin::from_config("https://pandaolate.ru").unwrap();
    let app = tor_web::router_with_postgres_reading_auth(
        catalog,
        PgReader::new(pool.clone()),
        PgAccounts::from_pool(pool),
        false,
        ORIGIN.to_owned(),
    );
    let token = generate_session_token();
    let digest = session_token_digest(&token);
    let hash = hex::encode(digest);
    let a = publish(&author, owner, book, 1, 'q', "First guest edition").await;
    let first = a.chapter_id;
    pg(
        &url,
        &format!(
            "INSERT INTO sessions(token_hash,user_id,expires_at)
             VALUES(decode('{hash}','hex'),{owner},now()+interval '1 day');
             INSERT INTO seo_chapter_sweep_checkpoint
                (render_generation,after_chapter_id,through_chapter_id,lease_epoch,
                 publication_at,publication_id)
             SELECT {FIRST},{first}-1,{first},1,created_at,id FROM outbox_events
             WHERE event_type='ChapterPublished' AND aggregate_id={first}"
        ),
    );
    let b = publish(&author, owner, book, 2, 'r', "New guest edition").await;
    let second = b.chapter_id;
    assert!(second > first);
    // New publication is outside the sweep's frozen range.
    let stale = search.claim_seo_sweep(FIRST).await.unwrap().unwrap();
    let hints = search.seo_publications(stale).await.unwrap();
    assert_eq!(hints.len(), 1);
    pg(
        &url,
        &format!(
            "UPDATE seo_chapter_sweep_checkpoint SET lease_until=now()-interval '1 second'
             WHERE render_generation={FIRST}"
        ),
    );
    assert!(!search
        .settle_seo_publications(stale, &hints[0])
        .await
        .unwrap());
    let batch = chapter_batch::advance_pg(&search, &reader, SeoMode::Public, &origin, FIRST)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(batch.stored, 2);
    assert_eq!(batch.publications, 1);
    assert!(!batch.lease_lost);
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT COUNT(*) FROM outbox_events WHERE event_type='ChapterPublished'
                 AND aggregate_id={second} AND delivered_at IS NULL AND lease_epoch=0"
            )
        ),
        "1"
    );
    pg(
        &url,
        &format!(
            "UPDATE seo_chapter_sweep_checkpoint SET next_step_at=now(),
                after_chapter_id={first}-1,through_chapter_id={second}
             WHERE render_generation={FIRST}"
        ),
    );
    let replay = chapter_batch::advance_pg(&search, &reader, SeoMode::Public, &origin, FIRST)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((replay.publications, replay.stored), (0, 0));
    let activate = format!("/{SECOND}/activate");
    let rollback = format!("/{FIRST}/rollback");
    assert_eq!(
        control(&app, &token, &activate, 0, true).await.0,
        StatusCode::FORBIDDEN
    );
    pg(
        &url,
        &format!(
            "INSERT INTO account_roles(user_id,role,is_active) VALUES({owner},'administrator',true)"
        ),
    );
    let pinned = search
        .switch_seo_generation(&digest, FIRST, FIRST, 0, SeoSwitch::Activate)
        .await
        .unwrap();
    assert_eq!(pinned.revision, 1);
    assert_eq!(search.seo_rollout(SECOND).await.unwrap().active, FIRST);
    let first_scope = IndexNowScope::new(true, Some(FIRST), false).unwrap();
    let second_scope = IndexNowScope::new(true, Some(SECOND), false).unwrap();
    let first_id = u64::try_from(first).unwrap();
    let baseline = search
        .indexnow_reconcile_chapter_hint(first_scope, first_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((baseline.changed, baseline.withdrawn), (1, 0));
    assert!(!search
        .indexnow_observe_verified_chapter(first_scope, first_id, true)
        .await
        .unwrap());
    assert_eq!(
        pg(
            &url,
            &format!("SELECT pending::integer FROM seo_indexnow_urls WHERE path='/reader/{first}'")
        ),
        "0"
    );
    assert_eq!(control(&app, &token, "", 1, true).await.0, StatusCode::OK);
    assert_eq!(
        control(&app, &token, &activate, 1, false).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        control(&app, &token, &activate, -1, true).await.0,
        StatusCode::PRECONDITION_REQUIRED
    );
    assert_eq!(
        control(&app, &token, &activate, 1, true).await.1,
        "EMPTY_GENERATION"
    );
    for id in [first, second] {
        let proof = prepare_pg(&search, &reader, id as u64)
            .await
            .unwrap()
            .unwrap();
        let path = format!("/reader/{id}");
        let page = prepare_page(&proof, SeoMode::Public, &origin, &path).unwrap();
        assert!(page.persist_evidence(&search, SECOND).await.unwrap());
        if id == first {
            assert_eq!(
                control(&app, &token, &activate, 1, true).await.1,
                "INCOMPLETE_GENERATION"
            );
            assert_eq!(search.seo_rollout(SECOND).await.unwrap().active, FIRST);
        }
    }
    // Preparing a different generation must not allow it to notify.
    assert!(search
        .indexnow_reconcile_chapter_hint(second_scope, first_id)
        .await
        .unwrap()
        .is_none());
    let (one, two) = tokio::join!(
        control(&app, &token, &activate, 1, true),
        control(&app, &token, &activate, 1, true)
    );
    assert!(matches!(
        (one.0, two.0),
        (StatusCode::OK, StatusCode::CONFLICT) | (StatusCode::CONFLICT, StatusCode::OK)
    ));
    assert_eq!(
        control(&app, &token, &rollback, 1, true).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(search.seo_rollout(SECOND).await.unwrap().active, SECOND);
    // Same visible text in a new renderer generation is not an edit.
    assert!(!search
        .indexnow_observe_verified_chapter(second_scope, first_id, true)
        .await
        .unwrap());
    pg(
        &url,
        &format!("UPDATE chapters SET title='Changed canonical title' WHERE id={first}"),
    );
    let changed = search
        .indexnow_reconcile_chapter_hint(second_scope, first_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((changed.changed, changed.withdrawn), (1, 0));
    assert_eq!(
        pg(
            &url,
            &format!("SELECT pending::integer FROM seo_indexnow_urls WHERE path='/reader/{first}'")
        ),
        "1"
    );
    // Receipt age alone must not produce a withdrawal. The known second
    // URL is withdrawn only when the live chapter gate actually closes.
    let second_id = u64::try_from(second).unwrap();
    search
        .indexnow_reconcile_chapter_hint(second_scope, second_id)
        .await
        .unwrap()
        .unwrap();
    pg(
        &url,
        &format!(
            "UPDATE seo_chapter_delivery_evidence SET verified_at=now()-interval '8 days'
             WHERE chapter_id={second} AND render_generation={SECOND}"
        ),
    );
    let expired = search
        .indexnow_reconcile_chapter_hint(second_scope, second_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((expired.changed, expired.withdrawn), (0, 0));
    pg(
        &url,
        &format!(
            "UPDATE chapters SET admin_hold=true WHERE id={second};
             UPDATE seo_indexnow_checkpoint SET after_id={first}-1,through_id={second}
             WHERE family='chapter'"
        ),
    );
    let repair = search
        .indexnow_reconcile_chapters(second_scope)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(repair.after_id, second);
    assert!(repair.completed_pass);
    assert_eq!(repair.withdrawn, 1);
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT (public_fingerprint IS NULL AND pending)::integer
                 FROM seo_indexnow_urls WHERE path='/reader/{second}'"
            )
        ),
        "1"
    );
    assert_eq!(
        control(&app, &token, &rollback, 2, true).await.0,
        StatusCode::OK
    );
    let result = search.seo_rollout(SECOND).await.unwrap();
    assert_eq!((result.active, result.revision), (FIRST, 3));
    let bucket = u32::try_from((second - 1) / 10_000).unwrap();
    assert!(!search
        .seo_verified_chapters_in_bucket(result.active, bucket)
        .await
        .unwrap()
        .iter()
        .any(|c| c.chapter_id == second as u64));
    // /tor_ci is shared with the last-administrator regression. Revoke
    // only this fixture's grant and prove the same live cookie loses access.
    pg(
        &url,
        &format!(
            "UPDATE account_roles SET is_active=false
             WHERE user_id={owner} AND role='administrator'"
        ),
    );
    assert_eq!(
        control(&app, &token, &activate, 3, true).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(search.seo_rollout(SECOND).await.unwrap(), result);
    assert_eq!(
        pg(&url, "SELECT COUNT(*) FROM seo_chapter_rollout_audit"),
        "3"
    );
    pg(
        &url,
        &format!(
            "DELETE FROM seo_indexnow_urls WHERE path IN ('/reader/{first}','/reader/{second}');
             DELETE FROM seo_indexnow_checkpoint WHERE family='chapter';
             DELETE FROM seo_chapter_rollout WHERE active_generation={FIRST} AND revision=3;
             DELETE FROM seo_chapter_sweep_checkpoint WHERE render_generation={FIRST};
             DELETE FROM seo_chapter_delivery_evidence WHERE render_generation IN ({FIRST},{SECOND});
             UPDATE books SET admin_hold=true WHERE id={book};
             UPDATE outbox_events SET dead_at=clock_timestamp()
             WHERE event_type='GuestPrefixPrepare' AND aggregate_id IN ({first},{second})
               AND delivered_at IS NULL AND dead_at IS NULL"
        ),
    );
}
