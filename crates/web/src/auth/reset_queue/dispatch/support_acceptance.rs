//! Real support service/handoff/source/worker under the HTTP-armed fence.
use super::*;
use crate::auth::reset_queue::support_reply::{handoff_once, pg, FixtureDns};
use std::time::Duration;
use tor_accounts::domain::email::disposable::DisposableMode;
use tor_contracts::auth::{Actor, SessionActor, UserId};
use tor_mail::{
    domain::MailOutcome,
    repositories::{launch::PgMailLaunch, PgMailQueue},
    services::{
        dispatch::WorkerStep,
        postbox::test_loopback::{SupportFixture, SupportReply},
    },
};
use tor_support::{domain::Requester, services::SupportService};

pub(crate) async fn exercise_support_worker(
    url: &str,
    admin: i64,
    fence: Arc<LaunchFence>,
    master: Arc<ProfileMasterKey>,
) {
    // pg() rejects every database except the disposable loopback tor_ci.
    let selectable = "purpose IN ('password_reset','support_reply')
        AND (status='pending' OR (status='deferred' AND next_attempt_at<=clock_timestamp()))";
    assert_eq!(
        pg(
            url,
            &format!("SELECT count(*) FROM mail_outbox WHERE {selectable}")
        ),
        "0"
    );
    let nonce = generate_session_token().to_ascii_lowercase();
    let address = format!("support-http-{nonce}@example.invalid");
    let user: i64 = pg(
        url,
        &format!(
            "INSERT INTO users(email_normalized,display_name,password_hash)
             VALUES('{address}','Support SMTP fixture','$argon2id$fixture') RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    pg(
        url,
        &format!(
            "INSERT INTO account_email_ownership
                (user_id,address_sha256,mailbox_revision,outbox_id,generation,issued_at,verified_at)
             SELECT id,sha256(convert_to(email_normalized,'UTF8')),mail_ownership_revision,
                    id,1,statement_timestamp(),statement_timestamp()
             FROM users WHERE id={user}"
        ),
    );
    let catalog = tor_books::repositories::PgCatalog::connect(url)
        .await
        .unwrap();
    let pool = catalog.pool().clone();
    let support = PgSupport::new(pool.clone());
    let service = SupportService::new(support.clone());
    let queue = PgMailQueue::new(pool.clone());
    let requester = Requester::User {
        id: user,
        guest: None,
    };
    service
        .send(
            &requester,
            "PRIVATE question — подробное описание проблемы для проверки службы поддержки.",
            None,
        )
        .await
        .unwrap();
    let chat = service
        .messages(&requester, None, None, 100)
        .await
        .unwrap()
        .chat;
    let reply = service
        .admin_send(
            SessionActor {
                actor: Actor {
                    user_id: UserId::new(admin).unwrap(),
                },
                author: false,
                moderator: false,
                administrator: true,
            },
            chat.id,
            "PRIVATE SUPPORT FIXTURE",
            Some("support-worker"),
            "support-worker",
        )
        .await
        .unwrap();
    assert!(support
        .pending_mail_replies(100)
        .await
        .unwrap()
        .iter()
        .any(|intent| intent.event_id.get() == reply.id && intent.recipient.get() == user));
    handoff_once(&support, &queue).await.unwrap();
    handoff_once(&support, &queue).await.unwrap();
    let filter = format!(
        "purpose='support_reply' AND event_id={} AND recipient_user_id={user}",
        reply.id
    );
    assert_eq!(
        pg(
            url,
            &format!("SELECT count(*) FROM mail_outbox WHERE {filter}")
        ),
        "1"
    );
    let outbox: i64 = pg(url, &format!("SELECT id FROM mail_outbox WHERE {filter}"))
        .parse()
        .unwrap();
    // Use the real product resolver with the explicit support selection;
    // no mutation of process-wide environment or alternative sender.
    let source = Arc::new(ResetSource {
        accounts: PgAccounts::from_pool(pool.clone()),
        signer: Arc::new(QuotaKeySigner::from_hex(&"4f".repeat(32)).unwrap()),
        preflight: Arc::new(RecipientPreflight::new(
            Arc::new(FixtureDns),
            DisposableMode::Observe,
        )),
        registration_enabled: false,
        support_enabled: true,
        support,
    });
    let worker = DispatchWorker::new(
        DispatchStores::new(pool.clone()),
        fence,
        source,
        master,
        ResetOrigin::new("https://books.example").unwrap(),
    );
    let launch = PgMailLaunch::new(pool);
    let before = launch.snapshot().await.unwrap().unwrap();
    // Preserve the real diagnostic charge and global pacing window.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let smtp = SupportFixture::start_managed(address, SupportReply::Accepted).await;
    assert_eq!(
        smtp.scope(Box::pin(worker.step())).await,
        WorkerStep::Terminal(MailOutcome::Accepted)
    );
    assert_eq!(smtp.scope(Box::pin(worker.step())).await, WorkerStep::Idle);
    let marker = smtp.finish().await;
    let row = pg(
        url,
        &format!(
            "SELECT m.status,m.generation,f.marker,f.provider_message_id,
                (SELECT count(*) FROM mail_send_reservations r WHERE r.outbox_id=m.id)
             FROM mail_outbox m JOIN mail_feedback_attempts f
               ON f.outbox_id=m.id AND f.generation=m.generation WHERE m.id={outbox}"
        ),
    );
    let fields: Vec<&str> = row.split('|').collect();
    assert_eq!(fields.len(), 5);
    assert_eq!(fields[0], "accepted");
    assert_eq!(fields[1], "1");
    assert_eq!(marker, format!("<tor-{}@pandaolate.ru>", fields[2]));
    assert_eq!(fields[3], "ci-support-worker");
    assert_eq!(fields[4], "1");
    let after = launch.snapshot().await.unwrap().unwrap();
    assert_eq!(
        after.review_cost().usage.unwrap().reserved_attempts,
        before.review_cost().usage.unwrap().reserved_attempts + 1
    );
    // Disposable fixture cleanup only. The month count remains charged.
    pg(
        url,
        &format!(
            "DELETE FROM mail_feedback_attempts WHERE outbox_id={outbox};
             DELETE FROM mail_send_reservations WHERE outbox_id={outbox};
             DELETE FROM users WHERE id={user}"
        ),
    );
}
