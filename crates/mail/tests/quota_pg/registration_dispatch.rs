//! Real common dispatch grant with a committed signup source. No network.
use super::*;
use tor_mail::{
    repositories::{launch::PgMailLaunch, postbox_feedback::PgPostboxFeedback},
    services::launch::LaunchFence,
};

pub(super) async fn exercise_registration_dispatch(pool: &PgPool, fence: &LaunchFence) {
    let queue = PgMailQueue::new(pool.clone());
    let quota = PgMailQuota::new(pool.clone());
    let launch = PgMailLaunch::new(pool.clone());
    let feedback = PgPostboxFeedback::new(pool.clone());
    let signer = QuotaKeySigner::from_hex(&"4f".repeat(32)).unwrap();

    // Account invalidation comes last: a charged but unstarted attempt
    // intentionally cannot advance the local activation counter.
    for (index, (outcome, invalidate, resend)) in [
        (MailOutcome::Accepted, false, false),
        (MailOutcome::Accepted, false, true),
        (MailOutcome::Uncertain, false, true),
        (MailOutcome::Failed, false, true),
        (MailOutcome::Uncertain, false, false),
        (MailOutcome::Failed, false, false),
        (MailOutcome::Cancelled, true, false),
    ]
    .into_iter()
    .enumerate()
    {
        clear(pool).await;
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let address = format!("registration-dispatch-{nonce}@example.invalid");
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO users(email_normalized,display_name,password_hash)
             VALUES($1,'Registration dispatch fixture','$argon2id$fixture') RETURNING id",
        )
        .bind(&address)
        .fetch_one(pool)
        .await
        .unwrap();
        let user = UserId::new(id).unwrap();
        let source = signer.keys(&address, None).unwrap().signup_source();
        sqlx::query(
            "INSERT INTO account_registration_mail_sources
                 (user_id,recipient_key,registration_ip_key,key_binding)
             VALUES($1,$2,NULL,$3)",
        )
        .bind(id)
        .bind(source.recipient_key.as_slice())
        .bind(source.key_binding.as_slice())
        .execute(pool)
        .await
        .unwrap();
        let event = if resend {
            let event: i64 = sqlx::query_scalar(
                "INSERT INTO account_registration_resend_requests
                     (id,user_id,mailbox_revision,address_sha256,recipient_key,key_binding)
                 SELECT id+1,id,mail_ownership_revision,
                        sha256(convert_to(email_normalized,'UTF8')),$2,$3
                 FROM users WHERE id=$1 RETURNING id",
            )
            .bind(id)
            .bind(source.recipient_key.as_slice())
            .bind(source.key_binding.as_slice())
            .fetch_one(pool)
            .await
            .unwrap();
            sqlx::query(
                "UPDATE account_registration_mail_sources SET superseded_at=clock_timestamp()
                 WHERE user_id=$1",
            )
            .bind(id)
            .execute(pool)
            .await
            .unwrap();
            // The expired previous proof is preserved until charged
            // preparation; only the distinct new attempt may replace it.
            sqlx::query(
                "INSERT INTO account_email_ownership
                     (user_id,address_sha256,mailbox_revision,outbox_id,generation,
                      challenge_sha256,issued_at,expires_at)
                 SELECT id,sha256(convert_to(email_normalized,'UTF8')),mail_ownership_revision,
                        9223372036854775807,1,$2,
                        statement_timestamp()-interval '31 minutes',
                        statement_timestamp()-interval '1 minute'
                 FROM users WHERE id=$1",
            )
            .bind(id)
            .bind([79_u8; 32].as_slice())
            .execute(pool)
            .await
            .unwrap();
            event
        } else {
            id
        };
        let claim = claim(&queue, user, event, MailPurpose::RegistrationConfirmation).await;
        let keys = signer
            .keys_for_registration(
                claim.intent,
                &address,
                RegistrationMailEvidence {
                    user_id: user,
                    source,
                },
            )
            .unwrap();
        let snapshot = launch.snapshot().await.unwrap().unwrap();
        let grant = fence.authorize_dispatch(&snapshot, claim).unwrap();
        let proof = [82 + index as u8; 32];

        assert!(feedback
            .prepare_registration_dispatch(&grant, "ci-identity", &proof, 1, keys)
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
        assert!(feedback
            .prepare_registration_dispatch(&grant, "ci-identity", &proof, 2, keys)
            .await
            .unwrap()
            .is_none());
        let prepared = feedback
            .prepare_registration_dispatch(&grant, "ci-identity", &proof, 1, keys)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(prepared.claim(), claim);
        let completion = prepared.registration_completion().unwrap();
        assert!(feedback
            .prepare_registration_dispatch(&grant, "ci-identity", &[84; 32], 1, keys)
            .await
            .unwrap()
            .is_none());
        if invalidate {
            sqlx::query("UPDATE users SET email_normalized=$2 WHERE id=$1")
                .bind(id)
                .bind(format!("registration-changed-{nonce}@example.invalid"))
                .execute(pool)
                .await
                .unwrap();
            assert!(launch.dispatch_start(prepared).await.unwrap().is_none());
        } else {
            let start = launch.dispatch_start(prepared).await.unwrap().unwrap();
            fence.consume_dispatch_start(start).unwrap();
        }
        // No real SMTP. Exercise the exact terminal accounting transaction.
        let receipt = format!("registration-receipt-{nonce}");
        let provider_id = (outcome == MailOutcome::Accepted).then_some(receipt.as_str());
        assert!(!feedback
            .finish_registration(&completion, "wrong-identity", outcome, provider_id)
            .await
            .unwrap());
        assert!(feedback
            .finish_registration(&completion, "ci-identity", outcome, provider_id)
            .await
            .unwrap());
        assert!(!feedback
            .finish_registration(&completion, "ci-identity", MailOutcome::Cancelled, None)
            .await
            .unwrap());
        let status: String = sqlx::query_scalar("SELECT status FROM mail_outbox WHERE id=$1")
            .bind(claim.id)
            .fetch_one(pool)
            .await
            .unwrap();
        assert_eq!(status, outcome.as_str());
        let live: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM account_email_ownership
             WHERE user_id=$1 AND challenge_sha256=$2 AND verified_at IS NULL)",
        )
        .bind(id)
        .bind(proof.as_slice())
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(
            live,
            matches!(outcome, MailOutcome::Accepted | MailOutcome::Uncertain)
        );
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
