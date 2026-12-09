//! Positive real HTTP -> PostgreSQL -> loopback SMTPS composition.
use super::*;
use tor_mail::services::{
    launch::{LaunchError, LaunchScope},
    postbox::test_loopback::{Fixture, ProbeFixture},
};

#[path = "visual.rs"]
mod visual;

pub(super) struct Scenario<'a> {
    pub app: &'a Router,
    pub url: &'a str,
    pub actor: i64,
    pub session: &'a str,
    pub csrf: &'a str,
    pub recipient: &'a str,
    pub launch: &'a PgMailLaunch,
    pub evidence: &'a [u8; 32],
    pub known: i64,
}

pub(super) async fn exercise(s: Scenario<'_>) {
    let profile_revision = pg(
        s.url,
        "SELECT revision FROM mail_postbox_profile WHERE singleton",
    );
    let form = format!(
        "csrf_token={}&revision={profile_revision}&identity_id=managed-loopback&sender=sender%40example.invalid&access=ci-user&secret=ci-only&current_password={PASSWORD}",
        s.csrf
    );
    assert_eq!(
        post(s.app, "/odmen/system-mail/profile", s.session, s.csrf, form)
            .await
            .0,
        StatusCode::SEE_OTHER
    );
    let before = s.launch.snapshot().await.unwrap().unwrap();
    let revision = before.policy_revision();
    let fence = Arc::new(LaunchFence::new());
    let signer = QuotaKeySigner::from_hex(&"4f".repeat(32)).unwrap();
    let keys = signer.keys(s.recipient, None).unwrap();
    let binding = hex::encode(keys.signup_source().key_binding);
    let prior_binding = pg(
        s.url,
        "SELECT coalesce(encode(key_binding,'hex'),'') FROM mail_send_budget_guard WHERE singleton",
    );
    assert!(prior_binding.is_empty() || prior_binding == binding);
    let test = Arc::new(TestRuntime {
        recipient: s.recipient.to_owned(),
        sender: OperatorTestSender::new(
            s.launch.clone(),
            fence.clone(),
            Arc::new(profile_master_key().unwrap()),
            Arc::new(signer),
            s.recipient.to_owned(),
        ),
    });
    let mail = ManagedMail::spawn(fence.clone(), Some(test), |mut stop| async move {
        if !*stop.borrow() {
            let _ = stop.changed().await;
        }
    });
    let managed = s.app.clone().layer(Extension(mail.control()));
    let (status, html) = post(
        &managed,
        REVIEW,
        s.session,
        s.csrf,
        format!(
            "csrf_token={}&revision={revision}&mode=operator_test",
            s.csrf
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("class=\"admin-form\""));
    assert!(html.contains("href=\"/odmen/system-mail\" aria-current=\"location\""));
    let challenge = challenge(&html);
    let review_html = html;
    let confirmation = format!(
        "csrf_token={}&challenge={challenge}&evidence_sha256={}&reviewed=yes&current_password={PASSWORD}&mode=operator_test",
        s.csrf,
        hex::encode(s.evidence)
    );
    let fixture = Fixture::start(s.recipient.to_owned()).await;
    let (status, html) = fixture
        .scope(post(
            &managed,
            CONFIRM,
            s.session,
            s.csrf,
            confirmation.clone(),
        ))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("SMTP принял письмо"));
    assert!(html.contains("Это не доказательство доставки"));
    assert!(html.contains("href=\"/odmen/system-mail\" aria-current=\"location\""));
    assert!(!html.contains(PASSWORD));
    assert!(!html.contains("ci-only"));
    assert_eq!(
        fixture
            .scope(post(&managed, CONFIRM, s.session, s.csrf, confirmation,))
            .await
            .0,
        StatusCode::CONFLICT
    );
    let received = fixture.finish_with_code().await;
    assert!(!html.contains(&received.delivery_code));
    let row = pg(
        s.url,
        &format!(
            "SELECT m.id,m.status,r.generation,f.marker,f.provider_message_id
             FROM mail_outbox m
             JOIN mail_send_reservations r ON r.outbox_id=m.id AND r.generation=m.generation
             JOIN mail_feedback_attempts f ON f.outbox_id=m.id AND f.generation=m.generation
             WHERE m.recipient_user_id={} AND m.purpose='operator_test'
             AND r.purpose=m.purpose",
            s.actor
        ),
    );
    let fields: Vec<&str> = row.split('|').collect();
    assert_eq!(fields.len(), 5);
    let outbox_id = fields[0].parse::<i64>().unwrap();
    assert_eq!(fields[1], "accepted");
    assert_eq!(fields[2], "1");
    assert_eq!(
        received.marker,
        format!("<tor-{}@pandaolate.ru>", fields[3])
    );
    assert_eq!(fields[4], "ci-loopback-receipt");
    assert_eq!(
        pg(
            s.url,
            &format!(
                "SELECT count(*) FROM mail_launch_activation_audit WHERE actor_user_id={} AND mode='operator_test'",
                s.actor
            )
        ),
        "1"
    );
    let after = s.launch.snapshot().await.unwrap().unwrap();
    assert_eq!(after.policy_revision(), revision + 1);
    assert_eq!(
        after.review_cost().usage.unwrap().reserved_attempts,
        s.known + 1
    );
    assert_eq!(
        post(
            &managed,
            "/odmen/system-mail/stop",
            s.session,
            s.csrf,
            format!("csrf_token={}", s.csrf)
        )
        .await
        .0,
        StatusCode::SEE_OTHER
    );
    let usage = after.review_cost().usage.unwrap();
    exercise_dispatch(
        &s,
        &managed,
        &fence,
        &received.delivery_code,
        fields[3],
        &usage,
    )
    .await;
    assert!(mail.drain().await);
    assert_eq!(
        pg(
            s.url,
            "SELECT enabled FROM mail_cost_policy WHERE singleton"
        ),
        "f"
    );
    // Disposable fixture cleanup only. Production never refunds or deletes
    // a charged attempt; the immutable activation audit is deliberately kept.
    pg(
        s.url,
        &format!(
            "DELETE FROM mail_feedback_attempts WHERE outbox_id={outbox_id};
             DELETE FROM mail_send_reservations WHERE outbox_id={outbox_id};
             DELETE FROM mail_outbox WHERE id={outbox_id}"
        ),
    );
    if prior_binding.is_empty() {
        pg(
            s.url,
            "UPDATE mail_send_budget_guard SET key_binding=NULL WHERE singleton
             AND NOT EXISTS(SELECT 1 FROM mail_send_reservations)
             AND NOT EXISTS(SELECT 1 FROM mail_feedback_attempts)
             AND NOT EXISTS(SELECT 1 FROM mail_recipient_suppression)",
        );
    }
    visual::capture(s.app, review_html, html).await;
}

// Complete the staged route using only the code captured from SMTP DATA.
// The subsequent fixture accepts exactly one non-sending AUTH/NOOP.
async fn exercise_dispatch(
    s: &Scenario<'_>,
    app: &Router,
    fence: &Arc<LaunchFence>,
    code: &str,
    marker: &str,
    usage: &MonthUsage,
) {
    let review = |revision: i64| {
        post(
            app,
            REVIEW,
            s.session,
            s.csrf,
            format!("csrf_token={}&revision={revision}&mode=dispatch", s.csrf),
        )
    };
    let stopped = s.launch.snapshot().await.unwrap().unwrap();
    assert_eq!(
        review(stopped.policy_revision()).await.0,
        StatusCode::CONFLICT
    );

    let reconcile = |revision: i64, evidence: &[u8; 32], reserved_attempts: i64| {
        post(
            app,
            "/odmen/system-mail/reconcile",
            s.session,
            s.csrf,
            format!(
                "csrf_token={}&revision={revision}&month={}&free_allowance={}&baseline_kopecks={}&rate_per_thousand={}&reserved_attempts={}&evidence_sha256={}&reviewed=yes",
                s.csrf,
                &usage.month_start[..7],
                usage.free_allowance,
                usage.baseline_kopecks,
                usage.rate_per_thousand,
                reserved_attempts,
                hex::encode(evidence)
            ),
        )
    };
    let confirm = |nonce: &str, evidence: &[u8; 32], supplied: &str| {
        post(
            app,
            CONFIRM,
            s.session,
            s.csrf,
            format!(
                "csrf_token={}&challenge={nonce}&evidence_sha256={}&reviewed=yes&current_password={PASSWORD}&mode=dispatch{supplied}",
                s.csrf,
                hex::encode(evidence)
            ),
        )
    };
    let probe = ProbeFixture::start().await;
    let valid = format!("&delivery_code={code}");
    // A repeated billing document is not fresh post-test evidence.
    assert_eq!(
        reconcile(
            stopped.policy_revision(),
            s.evidence,
            usage.reserved_attempts
        )
        .await
        .0,
        StatusCode::SEE_OTHER
    );
    let same = s.launch.snapshot().await.unwrap().unwrap();
    let (status, html) = review(same.policy_revision()).await;
    assert_eq!(status, StatusCode::OK);
    let nonce = challenge(&html);
    assert_eq!(
        probe.scope(confirm(&nonce, s.evidence, &valid)).await.0,
        StatusCode::CONFLICT
    );
    let evidence = [29; 32];
    assert_eq!(
        reconcile(same.policy_revision(), &evidence, usage.reserved_attempts)
            .await
            .0,
        StatusCode::SEE_OTHER
    );
    let ready = s.launch.snapshot().await.unwrap().unwrap();
    let (status, html) = review(ready.policy_revision()).await;
    assert_eq!(status, StatusCode::OK);
    let nonce = challenge(&html);
    assert!(html.contains("name=\"delivery_code\""));
    assert!(!html.contains(code));
    for supplied in ["".to_owned(), format!("&delivery_code={marker}")] {
        assert_eq!(
            probe.scope(confirm(&nonce, &evidence, &supplied)).await.0,
            StatusCode::CONFLICT
        );
    }
    assert_eq!(
        probe.scope(confirm(&nonce, &evidence, &valid)).await.0,
        StatusCode::SEE_OTHER
    );
    let active = s.launch.snapshot().await.unwrap().unwrap();
    assert_eq!(active.policy_revision(), ready.policy_revision() + 1);
    fence
        .permit_reservation(&active, LaunchScope::Dispatch)
        .unwrap();
    assert_eq!(
        LaunchFence::new().permit_reservation(&active, LaunchScope::Dispatch),
        Err(LaunchError::Stopped)
    );
    assert_eq!(
        active.review_cost().usage.unwrap().reserved_attempts,
        usage.reserved_attempts
    );
    assert_eq!(
        probe.scope(confirm(&nonce, &evidence, &valid)).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        pg(
            s.url,
            &format!(
                "SELECT count(*) FROM mail_launch_activation_audit WHERE actor_user_id={} AND mode='dispatch'",
                s.actor
            ),
        ),
        "1"
    );
    crate::auth::reset_queue::exercise_support_worker(
        s.url,
        s.actor,
        fence.clone(),
        Arc::new(profile_master_key().unwrap()),
    )
    .await;
    super::resend::exercise(s.url, app, fence.clone()).await;
    assert_eq!(
        post(
            app,
            "/odmen/system-mail/stop",
            s.session,
            s.csrf,
            format!("csrf_token={}", s.csrf)
        )
        .await
        .0,
        StatusCode::SEE_OTHER
    );
    let stopped_again = s.launch.snapshot().await.unwrap().unwrap();
    let next_evidence = [31; 32];
    assert_eq!(
        reconcile(
            stopped_again.policy_revision(),
            &next_evidence,
            stopped_again.review_cost().usage.unwrap().reserved_attempts,
        )
        .await
        .0,
        StatusCode::SEE_OTHER
    );
    let reviewed = s.launch.snapshot().await.unwrap().unwrap();
    let (status, html) = review(reviewed.policy_revision()).await;
    assert_eq!(status, StatusCode::OK);
    let nonce = challenge(&html);
    assert_eq!(
        probe.scope(confirm(&nonce, &next_evidence, &valid)).await.0,
        StatusCode::CONFLICT
    );
    probe.finish().await;
}
