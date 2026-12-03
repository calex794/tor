//! S057 / PERF-STATIC-04: actual SQLx completions and three private HTML routes.
use super::{call, text, ORIGIN};
use axum::http::{header, StatusCode};
use std::{
    collections::HashMap,
    future::Future,
    num::NonZeroU32,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, hash_password, session_token_digest},
};
use tor_books::repositories::PgCatalog;
use tor_reading::repositories::PgReader;
use tor_social::{repositories::mail::PgMail, services::MailService};
use tracing::{Event, Subscriber};
use tracing_subscriber::{layer::Context, prelude::*, Layer};

struct CompletionCount(Arc<AtomicU64>);

impl<S: Subscriber> Layer<S> for CompletionCount {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        // Count real SQLx completion events only. Never store query text,
        // parameters, or other fields. Test-local, not production telemetry.
        let metadata = event.metadata();
        if metadata.target() == "sqlx::query" && metadata.fields().field("elapsed_secs").is_some() {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }
}

// The test is current-thread; a thread-local subscriber measures the awaited
// operation without changing the global tracing subscriber or application code.
async fn measured<F: Future>(future: F) -> (F::Output, u64) {
    let count = Arc::new(AtomicU64::new(0));
    let subscriber = tracing_subscriber::registry().with(CompletionCount(count.clone()));
    let guard = tracing::subscriber::set_default(subscriber);
    let result = future.await;
    drop(guard);
    (result, count.load(Ordering::Relaxed))
}

async fn register(accounts: &PgAccounts, label: &str, hash: &str) -> (i64, String, String) {
    let session = generate_session_token();
    let csrf = generate_session_token();
    let id = accounts
        .register_with_session(
            &format!("{label}@example.invalid"),
            label,
            hash,
            &session_token_digest(&session),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    (
        id,
        format!("tor-dev-session={session}; tor-dev-csrf={csrf}"),
        csrf,
    )
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires isolated TEST_DATABASE_URL ending /tor_ci"]
async fn e_08_mail_peer_batch_preserves_html_and_bounds_query_completions() {
    let url = std::env::var("TEST_DATABASE_URL").expect("disposable PG");
    assert!(url.ends_with("/tor_ci") && url.contains("127.0.0.1"));
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool().clone();
    let accounts = PgAccounts::from_pool(pool.clone());
    let service = MailService::new(PgMail::new(pool.clone()));
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let hash = hash_password("MailPeerBatchFixture2026").unwrap();
    let (actor, cookie, csrf) = register(&accounts, &format!("perf-actor-{nonce}"), &hash).await;
    let outsider_name = format!("perf-outsider-{nonce}");
    let (_, outsider_cookie, _) = register(&accounts, &outsider_name, &hash).await;
    let mut peers = HashMap::new();
    for index in 0..100 {
        let label = format!("perf-peer-{nonce}-{index:03}");
        let (peer, _, _) = register(&accounts, &label, &hash).await;
        service.start(actor, peer).await.unwrap();
        peers.insert(peer, label);
    }

    let rows = service.mailbox(actor, None, 100).await.unwrap();
    assert_eq!(rows.len(), 100);
    let ids: Vec<_> = rows.iter().map(|row| row.peer_id).collect();

    // Real historical scalar path vs existing bounded batch projection:
    // same peer set and same display names, no SQL or time estimates.
    let (old, before) = measured(async {
        let mut old = HashMap::new();
        for id in &ids {
            old.insert(*id, accounts.user_display_name(*id).await.unwrap().unwrap());
        }
        old
    })
    .await;
    let (new, after) = measured(accounts.user_display_names(&ids)).await;
    let new: HashMap<_, _> = new.unwrap().into_iter().collect();
    assert_eq!(old, peers);
    assert_eq!(new, old);
    assert_eq!(before, 100, "historical scalar lookup completions");
    assert_eq!(after, 1, "batch lookup completions");

    // Missing IDs are omitted; duplicates cannot produce duplicate DB rows.
    let subset = accounts
        .user_display_names(&[ids[0], ids[0], i64::MAX])
        .await
        .unwrap();
    assert_eq!(subset, vec![(ids[0], peers[&ids[0]].clone())]);

    let app = tor_web::router_with_postgres_reading_auth(
        catalog,
        PgReader::new(pool),
        accounts,
        false,
        ORIGIN.to_owned(),
    );

    // One peer and 100 peers on the real HTTP path: SQLx completions must not
    // grow with page size. Permit a small constant difference for other
    // middleware work, while rejecting even partial scalar lookup regressions.
    let (one, small_count) = measured(call(&app, "GET", "/mail?limit=1", &cookie, "", &[])).await;
    assert_eq!(one.status(), StatusCode::OK);
    let one = text(one).await;
    assert!(one.contains(&peers[&ids[0]]));
    assert!(!one.contains(&peers[&ids[1]]));
    assert!(one.contains(&format!("after_id={}&amp;limit=1", rows[0].id)));

    let (full, full_count) = measured(call(&app, "GET", "/mail?limit=100", &cookie, "", &[])).await;
    assert_eq!(full.status(), StatusCode::OK);
    assert!(full.headers()[header::CACHE_CONTROL]
        .to_str()
        .unwrap()
        .contains("no-store"));
    let full = text(full).await;
    let mut previous = 0;
    for row in &rows {
        let link = format!(
            "href=\"/mail/{}\"><strong>{}</strong>",
            row.id, peers[&row.peer_id]
        );
        let position = full.find(&link).expect("authorized peer link");
        assert!(position > previous, "mailbox order changed");
        previous = position;
    }
    assert!(full.contains(&format!("after_id={}&amp;limit=100", rows[99].id)));
    assert!(!full.contains(&outsider_name));
    assert!(small_count > 0 && full_count > 0);
    assert!(
        full_count <= small_count + 4 && full_count < 40,
        "mailbox query count grew: one={small_count} full={full_count}"
    );

    let (groups, group_count) = measured(call(&app, "GET", "/mail/groups", &cookie, "", &[])).await;
    assert_eq!(groups.status(), StatusCode::OK);
    let groups = text(groups).await;
    for id in &ids {
        assert!(groups.contains(&format!("<option value=\"{id}\">{}</option>", peers[id])));
    }
    assert!(!groups.contains(&outsider_name));
    assert!(
        group_count > 0 && group_count < 40,
        "group list: {group_count}"
    );

    let form = format!(
        "title=Perf%20batch&peer_one={}&peer_two={}&csrf_token={csrf}",
        ids[0], ids[1],
    );
    let created = call(&app, "POST", "/mail/groups", &cookie, &form, &[]).await;
    assert_eq!(created.status(), StatusCode::SEE_OTHER);
    let invite_path = format!(
        "{}/invite",
        created.headers()[header::LOCATION].to_str().unwrap()
    );
    let (invite, invite_count) = measured(call(&app, "GET", &invite_path, &cookie, "", &[])).await;
    assert_eq!(invite.status(), StatusCode::OK);
    let invite = text(invite).await;
    for (index, id) in ids.iter().enumerate() {
        let option = format!("<option value=\"{id}\">{}</option>", peers[id]);
        assert_eq!(invite.contains(&option), index >= 2, "member filtering");
    }
    assert!(!invite.contains(&outsider_name));
    assert!(
        invite_count > 0 && invite_count < 40,
        "invite page: {invite_count}"
    );

    let denied = call(&app, "GET", &invite_path, &outsider_cookie, "", &[]).await;
    assert_eq!(denied.status(), StatusCode::NOT_FOUND);
    let empty = call(&app, "GET", "/mail", &outsider_cookie, "", &[]).await;
    assert_eq!(empty.status(), StatusCode::OK);
    let empty = text(empty).await;
    assert!(empty.contains("Диалогов пока нет."));
    assert!(!empty.contains(&peers[&ids[0]]));
    assert_eq!(
        call(&app, "GET", "/mail?limit=101", &cookie, "", &[])
            .await
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );

    eprintln!(
        "PERF_STATIC_04 peer_lookup={before}->{after} mailbox_1={small_count} mailbox_100={full_count} groups_100={group_count} invite_98={invite_count}"
    );
}
