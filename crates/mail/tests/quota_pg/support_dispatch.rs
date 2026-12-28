//! Disposable real PostgreSQL support dispatch grants. No DNS or SMTP.
use super::*;
use sha2::{Digest, Sha256};
use tor_mail::{
    repositories::{launch::PgMailLaunch, postbox_feedback::PgPostboxFeedback},
    services::launch::LaunchFence,
};

async fn fixture(pool: &PgPool, actor: i64, address: &str) -> (i64, i64) {
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES($1,'Support dispatch fixture','$argon2id$fixture') RETURNING id",
    )
    .bind(address)
    .fetch_one(pool)
    .await
    .unwrap();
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
    // Fixture-only durable source; support repository tests separately exercise
    // the real transactional reply/audit capture, including guest exclusion.
    let event: i64 = sqlx::query_scalar(
        "WITH chat AS (
             INSERT INTO support_conversations(requester_user_id) VALUES($1) RETURNING id
         ), message AS (
             INSERT INTO support_messages(conversation_id,sender_kind,sender_scope,sender_user_id,body)
             SELECT id,'admin','admin:fixture',$2,'PRIVATE SUPPORT FIXTURE' FROM chat
             RETURNING id,created_at
         ), audit AS (
             INSERT INTO admin_action_audit
                 (actor_id,action,resource_type,resource_id,request_id,outcome,occurred_at)
             SELECT $2,'support.reply','support_message',id,'mail-dispatch-fixture','success',created_at
             FROM message RETURNING resource_id
         )
         INSERT INTO support_reply_mail_sources(event_id,recipient_user_id,mailbox_revision,created_at)
         SELECT m.id,$1,1,m.created_at FROM message m JOIN audit a ON a.resource_id=m.id
         RETURNING event_id",
    )
    .bind(user)
    .bind(actor)
    .fetch_one(pool)
    .await
    .unwrap();
    (user, event)
}

pub(super) async fn exercise_support_dispatch(pool: &PgPool, fence: &LaunchFence, actor: i64) {
    let queue = PgMailQueue::new(pool.clone());
    let quota = PgMailQuota::new(pool.clone());
    let launch = PgMailLaunch::new(pool.clone());
    let feedback = PgPostboxFeedback::new(pool.clone());
    let signer = QuotaKeySigner::from_hex(&"4f".repeat(32)).unwrap();

    // Last case leaves the charged-but-unstarted counter intentionally
    // unconsumed; do not rearm the same process after it.
    for (outcome, invalidate_before_start, invalidate_after_start) in [
        (MailOutcome::Accepted, false, true),
        (MailOutcome::Uncertain, false, false),
        (MailOutcome::Failed, false, false),
        (MailOutcome::Cancelled, true, false),
    ] {
        clear(pool).await;
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let address = format!("support-dispatch-{nonce}@example.invalid");
        let (id, event) = fixture(pool, actor, &address).await;
        let user = UserId::new(id).unwrap();
        let claim = claim(&queue, user, event, MailPurpose::SupportReply).await;
        let digest: [u8; 32] = Sha256::digest(address.as_bytes()).into();
        let keys = signer
            .keys_for_support_reply(claim.intent, &address, 1, digest)
            .unwrap();
        let generic = signer.keys(&address, None).unwrap();
        let wrong_revision = signer
            .keys_for_support_reply(claim.intent, &address, 2, digest)
            .unwrap();
        let wrong_digest = signer
            .keys_for_support_reply(claim.intent, &address, 1, [9; 32])
            .unwrap();
        let wrong_recipient = signer
            .keys_for_support_reply(claim.intent, "other@example.invalid", 1, digest)
            .unwrap();
        let wrong_event = signer
            .keys_for_support_reply(
                MailIntent {
                    event_id: PositiveId::new(event + 1).unwrap(),
                    ..claim.intent
                },
                &address,
                1,
                digest,
            )
            .unwrap();
        let snapshot = launch.snapshot().await.unwrap().unwrap();
        let grant = fence.authorize_dispatch(&snapshot, claim).unwrap();
        for rejected in [generic, wrong_revision, wrong_digest, wrong_event] {
            assert_eq!(
                quota.reserve_dispatch(&grant, rejected).await.unwrap(),
                QuotaDecision::DispatchNotAuthorized
            );
        }
        assert!(feedback
            .prepare_support_reply_dispatch(&grant, "ci-identity", keys)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            quota.reserve_dispatch(&grant, keys).await.unwrap(),
            QuotaDecision::Reserved
        );
        assert!(feedback
            .prepare_dispatch(&grant, "ci-identity", keys)
            .await
            .unwrap()
            .is_none());
        for rejected in [
            generic,
            wrong_revision,
            wrong_digest,
            wrong_recipient,
            wrong_event,
        ] {
            assert!(feedback
                .prepare_support_reply_dispatch(&grant, "ci-identity", rejected)
                .await
                .unwrap()
                .is_none());
        }
        assert!(feedback
            .prepare_support_reply_dispatch(&grant, "wrong-identity", keys)
            .await
            .unwrap()
            .is_none());
        let prepared = feedback
            .prepare_support_reply_dispatch(&grant, "ci-identity", keys)
            .await
            .unwrap()
            .unwrap();
        let completion = prepared.support_completion().unwrap();
        assert_eq!(prepared.claim(), claim);
        assert!(prepared.registration_completion().is_none());
        assert!(feedback
            .prepare_support_reply_dispatch(&grant, "ci-identity", keys)
            .await
            .unwrap()
            .is_none());

        if invalidate_before_start {
            change_mailbox(pool, id, nonce).await;
            assert!(launch.dispatch_start(prepared).await.unwrap().is_none());
        } else {
            let start = launch.dispatch_start(prepared).await.unwrap().unwrap();
            fence.consume_dispatch_start(start).unwrap();
        }
        if invalidate_after_start {
            change_mailbox(pool, id, nonce).await;
        }
        let receipt = format!("support-receipt-{nonce}");
        let provider_id = (outcome == MailOutcome::Accepted).then_some(receipt.as_str());
        assert!(!feedback
            .finish_support_reply(&completion, "wrong-identity", outcome, provider_id)
            .await
            .unwrap());
        assert!(feedback
            .finish_support_reply(&completion, "ci-identity", outcome, provider_id)
            .await
            .unwrap());
        assert!(!feedback
            .finish_support_reply(&completion, "ci-identity", MailOutcome::Cancelled, None)
            .await
            .unwrap());
        let status: String = sqlx::query_scalar("SELECT status FROM mail_outbox WHERE id=$1")
            .bind(claim.id)
            .fetch_one(pool)
            .await
            .unwrap();
        assert_eq!(status, outcome.as_str());
        let saved: Option<String> = sqlx::query_scalar(
            "SELECT provider_message_id FROM mail_feedback_attempts
             WHERE outbox_id=$1 AND generation=$2",
        )
        .bind(claim.id)
        .bind(claim.generation)
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(saved.as_deref(), provider_id);
        let charged: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM mail_send_reservations WHERE outbox_id=$1 AND generation=$2",
        )
        .bind(claim.id)
        .bind(claim.generation)
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(charged, 1);
        sqlx::query("DELETE FROM users WHERE id=$1")
            .bind(id)
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM mail_feedback_attempts WHERE outbox_id=$1")
            .bind(claim.id)
            .execute(pool)
            .await
            .unwrap();
    }
    clear(pool).await;
}

async fn change_mailbox(pool: &PgPool, id: i64, nonce: u128) {
    sqlx::query("UPDATE users SET email_normalized=$2 WHERE id=$1")
        .bind(id)
        .bind(format!("support-changed-{nonce}@example.invalid"))
        .execute(pool)
        .await
        .unwrap();
}

#[cfg(feature = "test-mail-loopback")]
pub(super) mod worker;
