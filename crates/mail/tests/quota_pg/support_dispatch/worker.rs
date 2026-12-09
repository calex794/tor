//! Real PostgreSQL grant, common worker and actual loopback SMTPS.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::sync::Arc;
use tor_mail::{
    domain::postbox_profile::ProfileMasterKey,
    repositories::dispatch::DispatchStores,
    services::{
        dispatch::{
            DispatchSource, DispatchWorker, Resolve, ResolvedSupport, SourceDecision, WorkerStep,
        },
        postbox::{
            test_loopback::{SupportFixture, SupportReply},
            ResetOrigin,
        },
    },
};
use zeroize::Zeroizing;

struct FixtureSource {
    intent: MailIntent,
    address: String,
    keys: QuotaKeys,
}

impl DispatchSource for FixtureSource {
    fn purposes(&self) -> &'static [MailPurpose] {
        &[MailPurpose::SupportReply]
    }

    fn resolve(&self, claim: MailClaim) -> Resolve<'_> {
        Box::pin(async move {
            assert_eq!(claim.intent, self.intent);
            SourceDecision::SupportReply(
                ResolvedSupport::new(self.intent, self.address.clone(), self.keys).unwrap(),
            )
        })
    }

    fn fresh_reset_proof(&self) -> Option<Zeroizing<String>> {
        panic!("support must not mint a password reset proof")
    }

    fn fresh_registration_proof(&self) -> Option<Zeroizing<String>> {
        panic!("support must not mint a registration proof")
    }
}

fn worker(
    pool: &PgPool,
    fence: Arc<LaunchFence>,
    source: Arc<dyn DispatchSource>,
) -> DispatchWorker {
    DispatchWorker::new(
        DispatchStores::new(pool.clone()),
        fence,
        source,
        Arc::new(ProfileMasterKey::from_base64(1, &STANDARD.encode([7; 32])).unwrap()),
        ResetOrigin::new("https://books.example").unwrap(),
    )
}

async fn attempts(pool: &PgPool) -> i64 {
    PgMailLaunch::new(pool.clone())
        .snapshot()
        .await
        .unwrap()
        .unwrap()
        .review_cost()
        .usage
        .unwrap()
        .reserved_attempts
}

pub(in crate::quota_pg) async fn exercise(pool: &PgPool, fence: LaunchFence, actor: i64) {
    let queue = PgMailQueue::new(pool.clone());
    let fence = Arc::new(fence);
    recovery::mailbox_changed_after_auth(pool, fence.clone(), actor).await;
    let signer = QuotaKeySigner::from_hex(&"4f".repeat(32)).unwrap();
    for (reply, outcome, receipt) in [
        (
            SupportReply::Accepted,
            MailOutcome::Accepted,
            Some("ci-support-worker"),
        ),
        (
            SupportReply::LostAcknowledgement,
            MailOutcome::Uncertain,
            None,
        ),
    ] {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let address = format!("support-worker-{nonce}@example.invalid");
        let (user, event) = fixture(pool, actor, &address).await;
        let intent = MailIntent {
            purpose: MailPurpose::SupportReply,
            event_id: PositiveId::new(event).unwrap(),
            recipient: UserId::new(user).unwrap(),
        };
        let digest: [u8; 32] = Sha256::digest(address.as_bytes()).into();
        let keys = signer
            .keys_for_support_reply(intent, &address, 1, digest)
            .unwrap();
        let source = Arc::new(FixtureSource {
            intent,
            address: address.clone(),
            keys,
        });
        assert!(queue.enqueue(intent).await.unwrap());
        assert!(!queue.enqueue(intent).await.unwrap());
        // Honor the real global one-second pace after the diagnostic
        // reservation and between product sends; do not erase ledger rows.
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        let before = attempts(pool).await;
        let a = worker(pool, fence.clone(), source.clone());
        let b = worker(pool, fence.clone(), source.clone());
        let smtp = SupportFixture::start(address, reply).await;
        // Inline polling keeps both worker steps in the task-local TLS scope.
        // No real provider route is selected even if admission regresses.
        let (first, second) =
            Box::pin(smtp.scope(async { tokio::join!(a.step(), b.step()) })).await;
        assert!(
            (first == WorkerStep::Terminal(outcome) && second == WorkerStep::Busy)
                || (second == WorkerStep::Terminal(outcome) && first == WorkerStep::Busy)
        );
        // All worker calls, including negative/restart paths, remain
        // inside the loopback scope even if the worker logic regresses.
        let restarted = worker(pool, Arc::new(LaunchFence::new()), source);
        assert_eq!(
            smtp.scope(Box::pin(restarted.step())).await,
            WorkerStep::Stopped
        );
        if outcome == MailOutcome::Uncertain {
            assert_eq!(smtp.scope(Box::pin(a.step())).await, WorkerStep::Stopped);
            assert_eq!(smtp.scope(Box::pin(b.step())).await, WorkerStep::Stopped);
        } else {
            assert_eq!(smtp.scope(Box::pin(a.step())).await, WorkerStep::Idle);
        }
        let marker = smtp.finish().await;
        let row: (i64, i32, String, String, Option<String>, i64) = sqlx::query_as(
            "SELECT m.id,m.generation,m.status,f.marker,f.provider_message_id,
                    (SELECT count(*) FROM mail_send_reservations r WHERE r.outbox_id=m.id)
             FROM mail_outbox m JOIN mail_feedback_attempts f
               ON f.outbox_id=m.id AND f.generation=m.generation
             WHERE m.purpose='support_reply' AND m.event_id=$1 AND m.recipient_user_id=$2",
        )
        .bind(event)
        .bind(user)
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(row.1, 1);
        assert_eq!(row.2, outcome.as_str());
        assert_eq!(marker, format!("<tor-{}@pandaolate.ru>", row.3));
        assert_eq!(row.4.as_deref(), receipt);
        assert_eq!(row.5, 1);
        assert_eq!(attempts(pool).await, before + 1);
        assert!(!queue.enqueue(intent).await.unwrap());
        // Queue inspection independently proves no terminal-event replay.
        assert!(queue
            .claim_next_for(&[MailPurpose::SupportReply])
            .await
            .unwrap()
            .is_none());
        assert_eq!(attempts(pool).await, before + 1);
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM mail_feedback_attempts WHERE outbox_id=$1")
                .bind(row.0)
                .fetch_one(pool)
                .await
                .unwrap();
        assert_eq!(count, 1);
        // Only disposable fixture rows are removed; production never
        // refunds a charged send or erases a terminal outcome.
        sqlx::query("DELETE FROM users WHERE id=$1")
            .bind(user)
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM mail_feedback_attempts WHERE outbox_id=$1")
            .bind(row.0)
            .execute(pool)
            .await
            .unwrap();
    }
    clear(pool).await;
}

pub(in crate::quota_pg) mod recovery;
