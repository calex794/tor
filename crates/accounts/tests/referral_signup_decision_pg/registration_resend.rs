//! MAIL-AUTH-04a: actual account transaction and durable reference, not SMTP.
use super::*;
use tor_contracts::mail::{MailIntent, MailPurpose};
use tor_contracts::paid_delivery::PositiveId;

#[tokio::test]
#[ignore = "requires migrated disposable PostgreSQL 18 tor_ci"]
async fn mail_04_resend_source_is_session_bound_bounded_and_non_reused() {
    let db = pool().await;
    let accounts = PgAccounts::from_pool(db.clone());
    let email = unique_email("registration-resend");
    // Previously registered account without captured initial signup evidence.
    let id = signup(&accounts, &email, None, None).await.unwrap();
    let other_id = signup(&accounts, &unique_email("resend-other"), None, None)
        .await
        .unwrap();
    let actor = UserId::new(id).unwrap();
    let other = UserId::new(other_id).unwrap();
    let session = live_session_digest(&db, actor).await;
    let other_session = live_session_digest(&db, other).await;
    let candidate = accounts.mailbox_candidate(actor).await.unwrap().unwrap();
    let foreign = accounts.mailbox_candidate(other).await.unwrap().unwrap();
    let evidence = source(Some([41; 32]));
    for (digest, mailbox) in [(&other_session, &candidate), (&session, &foreign)] {
        assert!(accounts
            .request_registration_resend(actor, digest, mailbox, evidence)
            .await
            .unwrap()
            .is_none());
    }
    let old_proof = session_token_digest(&generate_session_token());
    seed_ownership(&db, actor, &old_proof).await;
    // A user cannot invalidate a still usable code by requesting another.
    assert!(accounts
        .request_registration_resend(actor, &session, &candidate, evidence)
        .await
        .unwrap()
        .is_none());
    sqlx::query(
        "UPDATE account_email_ownership SET
             issued_at=statement_timestamp()-interval '31 minutes',
             expires_at=statement_timestamp()-interval '1 minute'
         WHERE user_id=$1",
    )
    .bind(id)
    .execute(&db)
    .await
    .unwrap();
    let (a, b) = tokio::join!(
        accounts.request_registration_resend(actor, &session, &candidate, evidence),
        accounts.request_registration_resend(actor, &session, &candidate, evidence)
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_ne!(a.is_some(), b.is_some());
    let first = a.or(b).unwrap();
    assert_eq!(first.recipient, actor);
    assert_eq!(first.purpose, MailPurpose::RegistrationConfirmation);
    assert_ne!(first.event_id.get(), id);
    let unchanged: Vec<u8> =
        sqlx::query_scalar("SELECT challenge_sha256 FROM account_email_ownership WHERE user_id=$1")
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(unchanged, old_proof.to_vec());
    let (resolved, captured) = accounts
        .resolve_registration_resend(first)
        .await
        .unwrap()
        .unwrap();
    assert!(resolved.same_mailbox(&candidate));
    assert!(captured.source == evidence);
    let initial = MailIntent {
        event_id: PositiveId::new(id).unwrap(),
        ..first
    };
    let foreign_event = MailIntent {
        recipient: other,
        ..first
    };
    for wrong in [initial, foreign_event] {
        assert!(accounts
            .resolve_registration_resend(wrong)
            .await
            .unwrap()
            .is_none());
        assert!(!accounts
            .mark_registration_resend_enqueued(wrong)
            .await
            .unwrap());
    }
    assert!(accounts
        .pending_registration_resend_intents(1000)
        .await
        .unwrap()
        .contains(&first));
    assert!(accounts
        .pending_registration_resend_intents(0)
        .await
        .unwrap()
        .is_empty());
    assert!(accounts
        .mark_registration_resend_enqueued(first)
        .await
        .unwrap());
    assert!(!accounts
        .mark_registration_resend_enqueued(first)
        .await
        .unwrap());
    let restarted = PgAccounts::from_pool(db.clone());
    assert!(!restarted
        .pending_registration_resend_intents(100)
        .await
        .unwrap()
        .contains(&first));
    assert!(restarted
        .resolve_registration_resend(first)
        .await
        .unwrap()
        .is_some());

    // Age only disposable fixture data. A late acknowledgement cannot
    // change the new request; the old event never becomes valid again.
    sqlx::query(
        "UPDATE account_registration_resend_requests
         SET created_at=clock_timestamp()-interval '121 seconds' WHERE user_id=$1",
    )
    .bind(id)
    .execute(&db)
    .await
    .unwrap();
    let second = restarted
        .request_registration_resend(actor, &session, &candidate, evidence)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(first.event_id, second.event_id);
    assert!(!restarted
        .mark_registration_resend_enqueued(first)
        .await
        .unwrap());
    assert!(restarted
        .resolve_registration_resend(first)
        .await
        .unwrap()
        .is_none());
    sqlx::query(
        "UPDATE account_registration_resend_requests
         SET created_at=clock_timestamp()-interval '11 minutes' WHERE user_id=$1",
    )
    .bind(id)
    .execute(&db)
    .await
    .unwrap();
    assert!(restarted
        .resolve_registration_resend(second)
        .await
        .unwrap()
        .is_none());
    restarted.prune_security_data().await.unwrap();
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM account_registration_resend_requests WHERE user_id=$1",
    )
    .bind(id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(count, 0);

    // A concurrent verification invalidates pending requests; seed a new
    // live proof here using the same test-only ownership helper.
    let third = restarted
        .request_registration_resend(actor, &session, &candidate, evidence)
        .await
        .unwrap()
        .unwrap();
    sqlx::query("DELETE FROM account_email_ownership WHERE user_id=$1")
        .bind(id)
        .execute(&db)
        .await
        .unwrap();
    let live_proof = session_token_digest(&generate_session_token());
    seed_ownership(&db, actor, &live_proof).await;
    assert!(restarted
        .consume_email_ownership_proof(actor, &session, &live_proof)
        .await
        .unwrap());
    assert!(restarted
        .resolve_registration_resend(third)
        .await
        .unwrap()
        .is_none());
    assert!(restarted
        .request_registration_resend(actor, &session, &candidate, evidence)
        .await
        .unwrap()
        .is_none());
    for address in [unique_email("resend-away"), email] {
        sqlx::query("UPDATE users SET email_normalized=$2 WHERE id=$1")
            .bind(id)
            .bind(address)
            .execute(&db)
            .await
            .unwrap();
    }
    assert!(restarted
        .request_registration_resend(actor, &session, &candidate, evidence)
        .await
        .unwrap()
        .is_none());
    let fresh = restarted.mailbox_candidate(actor).await.unwrap().unwrap();
    let fourth = restarted
        .request_registration_resend(actor, &session, &fresh, evidence)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(third.event_id, fourth.event_id);
    sqlx::query("UPDATE sessions SET revoked_at=clock_timestamp() WHERE token_hash=$1")
        .bind(session.as_slice())
        .execute(&db)
        .await
        .unwrap();
    assert!(restarted
        .request_registration_resend(actor, &session, &fresh, evidence)
        .await
        .unwrap()
        .is_none());
    for user in [id, other_id] {
        sqlx::query("DELETE FROM users WHERE id=$1")
            .bind(user)
            .execute(&db)
            .await
            .unwrap();
    }
}
