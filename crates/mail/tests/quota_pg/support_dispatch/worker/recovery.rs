//! Deterministic cancellation after AUTH and crash after actual SMTP DATA.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

async fn setup(pool: &PgPool, actor: i64) -> (Arc<FixtureSource>, i64, u128) {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let address = format!("support-recovery-{nonce}@example.invalid");
    let (user, event) = fixture(pool, actor, &address).await;
    let intent = MailIntent {
        purpose: MailPurpose::SupportReply,
        event_id: PositiveId::new(event).unwrap(),
        recipient: UserId::new(user).unwrap(),
    };
    let digest: [u8; 32] = Sha256::digest(address.as_bytes()).into();
    let signer = QuotaKeySigner::from_hex(&"4f".repeat(32)).unwrap();
    let keys = signer
        .keys_for_support_reply(intent, &address, 1, digest)
        .unwrap();
    assert!(PgMailQueue::new(pool.clone())
        .enqueue(intent)
        .await
        .unwrap());
    (
        Arc::new(FixtureSource {
            intent,
            address,
            keys,
        }),
        user,
        nonce,
    )
}

async fn ready(pool: &PgPool, intent: MailIntent) -> bool {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM support_reply_mail_ready
         WHERE event_id=$1 AND recipient_user_id=$2 AND mailbox_revision=1)",
    )
    .bind(intent.event_id.get())
    .bind(intent.recipient.get())
    .fetch_one(pool)
    .await
    .unwrap()
}

struct InvalidateAfterAuth {
    source: Arc<FixtureSource>,
    pool: PgPool,
    nonce: u128,
    calls: AtomicUsize,
}

impl DispatchSource for InvalidateAfterAuth {
    fn purposes(&self) -> &'static [MailPurpose] {
        self.source.purposes()
    }

    fn resolve(&self, claim: MailClaim) -> Resolve<'_> {
        Box::pin(async move {
            assert_eq!(claim.intent, self.source.intent);
            assert!(ready(&self.pool, claim.intent).await);
            match self.calls.fetch_add(1, Ordering::SeqCst) {
                0 => self.source.resolve(claim).await,
                1 => {
                    // The common worker's second resolution is after real
                    // TLS authentication and before any quota reservation.
                    change_mailbox(&self.pool, claim.intent.recipient.get(), self.nonce).await;
                    assert!(!ready(&self.pool, claim.intent).await);
                    SourceDecision::Cancel
                }
                _ => panic!("unexpected support source replay"),
            }
        })
    }

    fn fresh_reset_proof(&self) -> Option<Zeroizing<String>> {
        self.source.fresh_reset_proof()
    }

    fn fresh_registration_proof(&self) -> Option<Zeroizing<String>> {
        self.source.fresh_registration_proof()
    }
}

pub(super) async fn mailbox_changed_after_auth(pool: &PgPool, fence: Arc<LaunchFence>, actor: i64) {
    let (source, user, nonce) = setup(pool, actor).await;
    let intent = source.intent;
    let smtp = SupportFixture::start(source.address.clone(), SupportReply::NoData).await;
    let invalidating = Arc::new(InvalidateAfterAuth {
        source,
        pool: pool.clone(),
        nonce,
        calls: AtomicUsize::new(0),
    });
    let before = attempts(pool).await;
    let dispatch = worker(pool, fence, invalidating.clone());
    assert_eq!(
        smtp.scope(Box::pin(dispatch.step())).await,
        WorkerStep::Terminal(MailOutcome::Cancelled)
    );
    assert_eq!(invalidating.calls.load(Ordering::SeqCst), 2);
    assert_eq!(smtp.finish().await, "");
    let row: (String, i32, i64, i64) = sqlx::query_as(
        "SELECT m.status,m.generation,
            (SELECT count(*) FROM mail_send_reservations r WHERE r.outbox_id=m.id),
            (SELECT count(*) FROM mail_feedback_attempts f WHERE f.outbox_id=m.id)
         FROM mail_outbox m WHERE m.purpose='support_reply'
          AND m.event_id=$1 AND m.recipient_user_id=$2",
    )
    .bind(intent.event_id.get())
    .bind(user)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(row, ("cancelled".to_owned(), 1, 0, 0));
    assert_eq!(attempts(pool).await, before);
    assert!(!PgMailQueue::new(pool.clone())
        .enqueue(intent)
        .await
        .unwrap());
    sqlx::query("DELETE FROM users WHERE id=$1")
        .bind(user)
        .execute(pool)
        .await
        .unwrap();
}

pub(in crate::quota_pg) async fn crash_after_data(pool: &PgPool, fence: LaunchFence, actor: i64) {
    let (source, user, _) = setup(pool, actor).await;
    let intent = source.intent;
    // Keep the diagnostic reservation and honor the real global pace.
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    let before = attempts(pool).await;
    let smtp =
        SupportFixture::start(source.address.clone(), SupportReply::HoldAcknowledgement).await;
    let dispatch = worker(pool, Arc::new(fence), source.clone());
    let wire_marker = smtp
        .scope(Box::pin(async {
            tokio::select! {
                marker = smtp.wait_data() => marker,
                step = dispatch.step() => panic!("worker ended before simulated crash: {step:?}"),
            }
        }))
        .await;
    // The losing select branch drops the in-flight worker future after
    // real DATA and before any acknowledgement or terminal DB write.
    drop(dispatch);
    let row: (i64, i32, String, String, Option<String>, i64) = sqlx::query_as(
        "SELECT m.id,m.generation,m.status,f.marker,f.provider_message_id,
            (SELECT count(*) FROM mail_send_reservations r WHERE r.outbox_id=m.id)
         FROM mail_outbox m JOIN mail_feedback_attempts f
           ON f.outbox_id=m.id AND f.generation=m.generation
         WHERE m.purpose='support_reply' AND m.event_id=$1 AND m.recipient_user_id=$2",
    )
    .bind(intent.event_id.get())
    .bind(user)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(row.1, 1);
    assert_eq!(row.2, "leased");
    assert_eq!(wire_marker, format!("<tor-{}@pandaolate.ru>", row.3));
    assert_eq!(row.4, None);
    assert_eq!(row.5, 1);
    assert_eq!(attempts(pool).await, before + 1);
    let restarted = worker(pool, Arc::new(LaunchFence::new()), source);
    assert_eq!(
        smtp.scope(Box::pin(restarted.step())).await,
        WorkerStep::Stopped
    );
    assert_eq!(smtp.finish().await, wire_marker);

    // Advance only this disposable lease to the expiry boundary. Do not
    // modify its charge, message identity, activation or outcome.
    let expired = sqlx::query(
        "UPDATE mail_outbox SET lease_until=clock_timestamp()-interval '1 second'
         WHERE id=$1 AND generation=$2 AND status='leased'",
    )
    .bind(row.0)
    .bind(row.1)
    .execute(pool)
    .await
    .unwrap();
    assert_eq!(expired.rows_affected(), 1);
    let queue = PgMailQueue::new(pool.clone());
    assert_eq!(queue.recover_expired().await.unwrap(), 1);
    assert_eq!(queue.recover_expired().await.unwrap(), 0);
    let recovered: (i32, String, String, Option<String>, i64) = sqlx::query_as(
        "SELECT m.generation,m.status,f.marker,f.provider_message_id,
            (SELECT count(*) FROM mail_send_reservations r WHERE r.outbox_id=m.id)
         FROM mail_outbox m JOIN mail_feedback_attempts f
           ON f.outbox_id=m.id AND f.generation=m.generation WHERE m.id=$1",
    )
    .bind(row.0)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(recovered, (row.1, "uncertain".to_owned(), row.3, None, 1));
    assert_eq!(attempts(pool).await, before + 1);
    assert!(!queue.enqueue(intent).await.unwrap());
    assert!(queue
        .claim_next_for(&[MailPurpose::SupportReply])
        .await
        .unwrap()
        .is_none());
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
    clear(pool).await;
}
