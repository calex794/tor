//! Disposable D/S035 witness for one discounted line's D-06 reversal.
use super::{balance, Fixture};
use sha2::{Digest, Sha256};
use tor_commerce::{
    domain::money::IdempotencyKey,
    repositories::{
        refund_approvals::{approval_step_up_payload_digest, PgDirectRefundApprovals},
        refund_requests::PgDirectRefundRequests,
    },
};

pub(super) async fn seed_approved_terms(f: &Fixture) {
    let owner: i64 = sqlx::query_scalar("SELECT owner_user_id FROM books WHERE id=$1")
        .bind(f.book)
        .fetch_one(&f.pool)
        .await
        .unwrap();
    let policy = format!("ci:volume-refund:{}", f.book);
    let terms = format!("ci:volume-revenue:{}", f.book);
    sqlx::query(
        "INSERT INTO finance_direct_refund_policy_catalog
           (version,approval_reference,approved_by_user_id,approved_at,effective_at,window_seconds)
         VALUES($1,$2,$3,now()-interval '2 days',now()-interval '1 day',86400)",
    )
    .bind(&policy)
    .bind(format!("ci:volume-policy-approved:{}", f.book))
    .bind(owner)
    .execute(&f.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO finance_revenue_terms
           (book_id,policy_version,platform_fee_bps,refund_policy_version,refund_window_seconds)
         VALUES($1,$2,2000,$3,86400)",
    )
    .bind(f.book)
    .bind(&terms)
    .bind(&policy)
    .execute(&f.pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO finance_revenue_term_states(book_id,policy_version) VALUES($1,$2)")
        .bind(f.book)
        .bind(&terms)
        .execute(&f.pool)
        .await
        .unwrap();
}

pub(super) async fn prove_refund(f: &Fixture, purchase: i64, paid: i64, balance_before: i64) {
    assert!(
        (1..100).contains(&paid),
        "fixture must quote a discounted 100-kopeck chapter"
    );
    let (gross, platform, creator): (i64, i64, i64) = sqlx::query_as(
        "SELECT gross_minor,platform_fee_minor,creator_pool_minor
         FROM finance_chapter_postings WHERE purchase_id=$1",
    )
    .bind(purchase)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(gross, paid);
    assert_eq!(platform + creator, paid);
    // Later author preferences must not rewrite the refund amount.
    sqlx::query(
        "UPDATE books SET batch_discount_override_percent=0,
                 batch_discount_revision=batch_discount_revision+1 WHERE id=$1",
    )
    .bind(f.book)
    .execute(&f.pool)
    .await
    .unwrap();
    let key = IdempotencyKey::parse(&format!("{}8", "R".repeat(42))).unwrap();
    let request = PgDirectRefundRequests::new(f.pool.clone())
        .request_once(f.buyer, purchase, &key, "not read in the fixture")
        .await
        .unwrap()
        .request_id;
    let admin: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES($1,'S035 refund observer','$argon2id$ci') RETURNING id",
    )
    .bind(format!("s035_volume_refund_admin_{}@example.test", f.book))
    .fetch_one(&f.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO account_roles(user_id,role,is_active) VALUES($1,'administrator',TRUE)",
    )
    .bind(admin)
    .execute(&f.pool)
    .await
    .unwrap();
    let reason = "verify exact discounted reversal";
    let token = format!("{}8", "S".repeat(42));
    let proof = Sha256::digest(token.as_bytes());
    let session: [u8; 32] = Sha256::digest(format!("s035:volume-refund:{admin}")).into();
    let intent = approval_step_up_payload_digest(admin, request, 1, reason);
    sqlx::query(
        "INSERT INTO sessions(
            user_id,token_hash,expires_at,step_up_proof_hash,step_up_scope,
            step_up_resource_id,step_up_revision,step_up_payload_digest,
            step_up_issued_at,step_up_expires_at)
         VALUES($1,$2,statement_timestamp()+interval '1 hour',
                $3,'finance.refund.approve.v1',$4,1,$5,
                statement_timestamp(),statement_timestamp()+interval '5 minutes')",
    )
    .bind(admin)
    .bind(session.as_slice())
    .bind(proof.as_slice())
    .bind(request)
    .bind(intent.as_slice())
    .execute(&f.pool)
    .await
    .unwrap();
    let refunds = PgDirectRefundApprovals::new(f.pool.clone());
    let result = refunds
        .approve_once(admin, &session, &token, request, 1, reason)
        .await
        .unwrap();
    assert_eq!(result.credited_minor, paid);
    assert_eq!(balance(&f.pool, f.buyer).await, balance_before + paid);
    let reversals: (i64, i64) = sqlx::query_as(
        "SELECT platform_reversal_minor,creator_reversal_minor
         FROM finance_direct_refund_postings WHERE purchase_id=$1",
    )
    .bind(purchase)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(reversals, (platform, creator));
    let replay = refunds
        .approve_once(admin, &session, &token, request, 1, reason)
        .await
        .unwrap();
    assert!(replay.replayed);
    assert_eq!(balance(&f.pool, f.buyer).await, balance_before + paid);
    let count_revoked: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM chapter_purchase_revocations r
         JOIN chapter_purchase_facts p ON p.id=r.purchase_id WHERE p.user_id=$1 AND r.reason='refund'",
    )
    .bind(f.buyer)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(count_revoked, 1);
    // Isolated fixture: do not leave a global admin in the shared CI schema.
    sqlx::query(
        "UPDATE account_roles SET is_active=FALSE WHERE user_id=$1 AND role='administrator'",
    )
    .bind(admin)
    .execute(&f.pool)
    .await
    .unwrap();
}
