//! Real replacement confirmation SMTP under the isolated HTTP-armed fence.
use super::*;
use crate::auth::reset_queue::{
    registration,
    support_reply::{pg, FixtureDns},
};
use std::time::Duration;
use tor_accounts::domain::email::disposable::DisposableMode;
use tor_mail::{
    domain::MailOutcome,
    repositories::{launch::PgMailLaunch, PgMailQueue},
    services::{dispatch::WorkerStep, postbox::test_loopback::RegistrationFixture},
};

pub(crate) async fn deliver_registration_resend(
    url: &str,
    user: i64,
    address: String,
    fence: Arc<LaunchFence>,
    master: Arc<ProfileMasterKey>,
) -> Zeroizing<String> {
    let catalog = tor_books::repositories::PgCatalog::connect(url)
        .await
        .unwrap();
    let pool = catalog.pool().clone();
    let accounts = PgAccounts::from_pool(pool.clone());
    let queue = PgMailQueue::new(pool.clone());
    registration::handoff_once(&accounts, &queue).await.unwrap();
    registration::handoff_once(&accounts, &queue).await.unwrap();
    let recipient = format!("purpose='registration_confirmation' AND recipient_user_id={user}");
    assert_eq!(
        pg(
            url,
            &format!("SELECT count(*) FROM mail_outbox WHERE {recipient} AND event_id <> {user}")
        ),
        "1"
    );
    assert_eq!(
        pg(url, &format!("SELECT count(*) FROM mail_outbox WHERE purpose IN ('password_reset','registration_confirmation') AND status IN ('pending','deferred') AND recipient_user_id <> {user}")),
        "0"
    );
    let source = Arc::new(ResetSource {
        accounts,
        signer: crate::auth::reset_queue::configured_signer().unwrap(),
        preflight: Arc::new(RecipientPreflight::new(
            Arc::new(FixtureDns),
            DisposableMode::Observe,
        )),
        registration_enabled: true,
        support_enabled: false,
        support: PgSupport::new(pool.clone()),
    });
    let worker = DispatchWorker::new(
        DispatchStores::new(pool.clone()),
        fence,
        source,
        master,
        ResetOrigin::new("https://books.example").unwrap(),
    );
    let launch = PgMailLaunch::new(pool);
    let reserved = launch
        .snapshot()
        .await
        .unwrap()
        .unwrap()
        .review_cost()
        .usage
        .unwrap()
        .reserved_attempts;
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let smtp = RegistrationFixture::start(address).await;
    assert_eq!(
        smtp.scope(Box::pin(worker.step())).await,
        WorkerStep::Terminal(MailOutcome::Accepted)
    );
    assert_eq!(smtp.scope(Box::pin(worker.step())).await, WorkerStep::Idle);
    let proof = smtp.finish().await;
    assert_eq!(
        pg(url, &format!("SELECT count(*) FROM mail_feedback_attempts f JOIN mail_outbox m ON f.outbox_id=m.id AND f.generation=m.generation WHERE m.purpose='registration_confirmation' AND m.recipient_user_id={user} AND m.status='accepted' AND f.provider_message_id='ci-registration-resend'")),
        "1"
    );
    assert_eq!(
        launch
            .snapshot()
            .await
            .unwrap()
            .unwrap()
            .review_cost()
            .usage
            .unwrap()
            .reserved_attempts,
        reserved + 1
    );
    proof
}
