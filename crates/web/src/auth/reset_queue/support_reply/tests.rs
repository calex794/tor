use super::*;

use std::{process::Command, sync::Arc, time::SystemTime};
use tor_accounts::{
    domain::email::disposable::DisposableMode,
    services::recipient_dns::{DnsAnswer, Lookup, MailDnsResolver, MxRecord},
};
use tor_contracts::{
    auth::{Actor, SessionActor, UserId},
    mail::MailIntent,
    paid_delivery::PositiveId,
};
use tor_support::{domain::Requester, services::SupportService};

#[test]
fn support_delivery_requires_both_exact_enable_flags() {
    for worker in [None, Some("0"), Some("1"), Some("invalid")] {
        for dispatch in [None, Some("0"), Some("1"), Some("invalid")] {
            assert_eq!(
                enabled(worker, dispatch),
                worker == Some("1") && dispatch == Some("1")
            );
        }
    }
}

pub(in crate::auth::reset_queue) fn pg(url: &str, statement: &str) -> String {
    assert!(url.starts_with("postgresql://tor_app:"));
    assert_eq!(
        url.rsplit_once('@').map(|(_, target)| target),
        Some("127.0.0.1:5432/tor_ci")
    );
    let result = Command::new("psql")
        .args([
            "-XAtq",
            "-v",
            "ON_ERROR_STOP=1",
            "--dbname",
            url,
            "--command",
            statement,
        ])
        .env("PGCONNECT_TIMEOUT", "5")
        .env(
            "PGOPTIONS",
            "-c statement_timeout=8000 -c lock_timeout=5000",
        )
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "disposable support fixture SQL failed"
    );
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
}

pub(in crate::auth::reset_queue) struct FixtureDns;

impl MailDnsResolver for FixtureDns {
    fn mx<'a>(&'a self, domain: &'a str) -> Lookup<'a, Vec<MxRecord>> {
        assert_eq!(domain, "example.invalid");
        Box::pin(async {
            DnsAnswer::Records {
                value: vec![MxRecord {
                    preference: 10,
                    exchange: "mx.example.invalid.".into(),
                }],
                ttl: 60,
            }
        })
    }

    fn a<'a>(&'a self, _: &'a str) -> Lookup<'a, ()> {
        panic!("explicit MX must not fall back to A")
    }

    fn aaaa<'a>(&'a self, _: &'a str) -> Lookup<'a, ()> {
        panic!("explicit MX must not fall back to AAAA")
    }
}

#[tokio::test]
#[ignore = "requires migrated disposable tor_ci; no network DNS or SMTP"]
async fn mail_06_support_handoff_pg() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let nonce = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let address = format!("support-handoff-{nonce}@example.invalid");
    let user: i64 = pg(
        &url,
        &format!(
            "INSERT INTO users(email_normalized,display_name,password_hash)
             VALUES('{address}','Support handoff fixture','$argon2id$fixture') RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let admin: i64 = pg(
        &url,
        &format!(
            "INSERT INTO users(email_normalized,display_name,password_hash)
             VALUES('support-admin-{nonce}@example.invalid','Support fixture','$argon2id$fixture')
             RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let catalog = tor_books::repositories::PgCatalog::connect(&url)
        .await
        .unwrap();
    let accounts = PgAccounts::from_pool(catalog.pool());
    let support = PgSupport::new(catalog.pool());
    let queue = PgMailQueue::new(catalog.pool());
    let service = SupportService::new(support.clone());
    let requester = Requester::User {
        id: user,
        guest: None,
    };
    let actor = || SessionActor {
        actor: Actor {
            user_id: UserId::new(admin).unwrap(),
        },
        author: false,
        moderator: false,
        administrator: true,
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
    let before = service
        .admin_send(
            actor(),
            chat.id,
            "Before verification",
            Some("before"),
            "before",
        )
        .await
        .unwrap();
    let intent = |event| MailIntent {
        purpose: MailPurpose::SupportReply,
        event_id: PositiveId::new(event).unwrap(),
        recipient: UserId::new(user).unwrap(),
    };
    assert!(!support.owns_mail_reply(intent(before.id)).await.unwrap());
    pg(
        &url,
        &format!(
            "INSERT INTO account_email_ownership
                (user_id,address_sha256,mailbox_revision,outbox_id,generation,issued_at,verified_at)
             SELECT id,sha256(convert_to(email_normalized,'UTF8')),mail_ownership_revision,
                    id,1,statement_timestamp(),statement_timestamp()
             FROM users WHERE id={user}"
        ),
    );
    let reply = service
        .admin_send(actor(), chat.id, "PRIVATE reply", Some("reply"), "reply")
        .await
        .unwrap();
    let intent = intent(reply.id);
    assert!(support
        .pending_mail_replies(100)
        .await
        .unwrap()
        .contains(&intent));

    // Simulate process loss after a committed enqueue, before source acknowledgement.
    assert!(queue.enqueue(intent).await.unwrap());
    handoff_once(&support, &queue).await.unwrap();
    handoff_once(&PgSupport::new(catalog.pool().clone()), &queue)
        .await
        .unwrap();
    assert!(!support
        .pending_mail_replies(100)
        .await
        .unwrap()
        .contains(&intent));
    let outbox: i64 = pg(
        &url,
        &format!(
            "SELECT id FROM mail_outbox WHERE purpose='support_reply'
             AND event_id={} AND recipient_user_id={user}",
            reply.id
        ),
    )
    .parse()
    .unwrap();
    let claim = MailClaim {
        id: outbox,
        generation: 1,
        intent,
    };
    let signer = QuotaKeySigner::from_hex(&"4f".repeat(32)).unwrap();
    let preflight = RecipientPreflight::new(Arc::new(FixtureDns), DisposableMode::Observe);
    assert!(matches!(
        resolve(&accounts, &support, &signer, &preflight, claim).await,
        SourceDecision::SupportReply(_)
    ));
    pg(
        &url,
        &format!(
            "UPDATE users SET email_normalized='support-changed-{nonce}@example.invalid'
             WHERE id={user}"
        ),
    );
    assert!(matches!(
        resolve(&accounts, &support, &signer, &preflight, claim).await,
        SourceDecision::Cancel
    ));
    pg(
        &url,
        &format!("DELETE FROM users WHERE id IN ({user},{admin})"),
    );
}
