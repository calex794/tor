//! Disposable PostgreSQL acceptance: exact support source, without transport.
use super::*;
use tor_contracts::{
    mail::{MailIntent, MailPurpose},
    paid_delivery::PositiveId,
};

fn intent(event: i64, user: i64) -> MailIntent {
    MailIntent {
        purpose: MailPurpose::SupportReply,
        event_id: PositiveId::new(event).unwrap(),
        recipient: UserId::new(user).unwrap(),
    }
}

async fn verify_fixture(pool: &PgPool, user: i64) {
    // Disposable proof fixture only; not a production verification path.
    sqlx::query(
        "INSERT INTO account_email_ownership
             (user_id,address_sha256,mailbox_revision,outbox_id,generation,issued_at,verified_at)
         SELECT id,sha256(convert_to(email_normalized,'UTF8')),mail_ownership_revision,
                id,1,statement_timestamp(),statement_timestamp()
         FROM users WHERE id=$1",
    )
    .bind(user)
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "isolated TEST_DATABASE_URL ending /tor_ci"]
async fn mail_05_support_source_requires_owned_audited_admin_reply() {
    let (pool, users) = fixture().await;
    let repo = PgSupport::new(pool.clone());
    let service = SupportService::new(repo.clone());
    let requester = Requester::User {
        id: users[0],
        guest: None,
    };
    let initial = service
        .send(
            &requester,
            "PRIVATE REQUEST — подробное описание проблемы для проверки службы поддержки.",
            None,
        )
        .await
        .unwrap();
    let chat = service
        .messages(&requester, None, None, 100)
        .await
        .unwrap()
        .chat;
    let early = service
        .admin_send(
            admin(users[2], true),
            chat.id,
            "BEFORE PROOF",
            Some("before-proof"),
            "mail-before-proof",
        )
        .await
        .unwrap();
    assert!(!repo
        .owns_mail_reply(intent(early.id, users[0]))
        .await
        .unwrap());
    verify_fixture(&pool, users[0]).await;
    verify_fixture(&pool, users[1]).await;
    let replay = service
        .admin_send(
            admin(users[2], true),
            chat.id,
            "BEFORE PROOF",
            Some("before-proof"),
            "mail-before-replay",
        )
        .await
        .unwrap();
    assert_eq!(early.id, replay.id);
    assert!(!repo
        .owns_mail_reply(intent(early.id, users[0]))
        .await
        .unwrap());

    let reply = service
        .admin_send(
            admin(users[2], true),
            chat.id,
            "PRIVATE REPLY",
            Some("verified-reply"),
            "mail-source-fixture",
        )
        .await
        .unwrap();
    let owned = intent(reply.id, users[0]);
    assert_eq!(repo.mail_reply_revision(owned).await.unwrap(), Some(1));
    let replay = service
        .admin_send(
            admin(users[2], true),
            chat.id,
            "PRIVATE REPLY",
            Some("verified-reply"),
            "mail-source-replay",
        )
        .await
        .unwrap();
    assert_eq!(reply.id, replay.id);
    assert!(!repo
        .owns_mail_reply(intent(reply.id, users[1]))
        .await
        .unwrap());
    assert!(!repo
        .owns_mail_reply(intent(initial.id, users[0]))
        .await
        .unwrap());
    assert!(!repo
        .owns_mail_reply(MailIntent {
            purpose: MailPurpose::ProjectNews,
            ..owned
        })
        .await
        .unwrap());

    let pending = repo.pending_mail_replies(1000).await.unwrap();
    assert!(pending.len() <= 100);
    assert_eq!(pending.iter().filter(|item| **item == owned).count(), 1);
    assert!(!repo
        .mark_mail_reply_enqueued(intent(reply.id, users[1]))
        .await
        .unwrap());
    assert!(repo.mark_mail_reply_enqueued(owned).await.unwrap());
    assert!(!repo.mark_mail_reply_enqueued(owned).await.unwrap());
    assert!(!PgSupport::new(pool.clone())
        .pending_mail_replies(100)
        .await
        .unwrap()
        .contains(&owned));
    assert!(repo.owns_mail_reply(owned).await.unwrap());

    let hash = guest(users[1]);
    let guest = Requester::Guest(hash);
    service
        .send(
            &guest,
            "guest question — подробное описание проблемы для проверки службы поддержки.",
            None,
        )
        .await
        .unwrap();
    let guest_chat = service
        .messages(&guest, None, None, 100)
        .await
        .unwrap()
        .chat;
    let guest_reply = service
        .admin_send(
            admin(users[2], true),
            guest_chat.id,
            "guest reply",
            Some("guest-reply"),
            "mail-guest-fixture",
        )
        .await
        .unwrap();
    let claimed = Requester::User {
        id: users[1],
        guest: Some(hash),
    };
    let target = service.messages(&claimed, None, None, 100).await.unwrap();
    assert!(target
        .messages
        .iter()
        .any(|message| message.id == guest_reply.id));
    assert!(!repo
        .owns_mail_reply(intent(guest_reply.id, users[1]))
        .await
        .unwrap());
    let replay = service
        .admin_send(
            admin(users[2], true),
            target.chat.id,
            "guest reply",
            Some("guest-reply"),
            "mail-guest-replay",
        )
        .await
        .unwrap();
    assert_eq!(replay.id, guest_reply.id);
    assert!(!repo
        .owns_mail_reply(intent(guest_reply.id, users[1]))
        .await
        .unwrap());

    // Even re-verifying the former mailbox cannot restore this event.
    let original: String = sqlx::query_scalar("SELECT email_normalized FROM users WHERE id=$1")
        .bind(users[0])
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE users SET email_normalized=$2 WHERE id=$1")
        .bind(users[0])
        .bind(format!("changed-support-{}@example.invalid", users[0]))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE users SET email_normalized=$2 WHERE id=$1")
        .bind(users[0])
        .bind(&original)
        .execute(&pool)
        .await
        .unwrap();
    verify_fixture(&pool, users[0]).await;
    assert!(!repo.owns_mail_reply(owned).await.unwrap());

    sqlx::query("DELETE FROM users WHERE id=ANY($1)")
        .bind(&users)
        .execute(&pool)
        .await
        .unwrap();
    assert!(!repo.owns_mail_reply(owned).await.unwrap());
}
