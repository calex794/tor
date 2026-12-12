//! Real D financial support refund against the historical V1 purchase.
//! Only the disposable administrator step-up proof is fixture setup.
use super::*;
use sha2::{Digest, Sha256};
use tor_commerce::repositories::{
    admin_support_refunds::PgSupportRefunds,
    refund_approvals::{approval_step_up_payload_digest, PgDirectRefundApprovals},
};

pub(super) fn terms(fixture: &Fixture<'_>) {
    let book = fixture.book;
    pg(
        fixture.url,
        &format!(
            "INSERT INTO finance_revenue_terms
             (book_id,policy_version,platform_fee_bps,refund_policy_version,refund_window_seconds)
             VALUES({book},'ci:drop-u-history-terms',2000,'ci:drop-u-history-support',86400);
             INSERT INTO finance_revenue_term_states(book_id,policy_version)
             VALUES({book},'ci:drop-u-history-terms')"
        ),
    );
}

async fn prepare(
    fixture: &Fixture<'_>,
    pool: &sqlx::PgPool,
    buyer: &Buyer,
    digest: &[u8; 32],
) -> i64 {
    let user_id = buyer.actor.user_id.get();
    let conversation = scalar(
        fixture.url,
        &format!(
            "INSERT INTO support_conversations(requester_user_id)
             VALUES({user_id}) RETURNING id"
        ),
    );
    pg(
        fixture.url,
        &format!(
            "INSERT INTO support_messages
             (conversation_id,sender_kind,sender_scope,sender_user_id,body)
             VALUES({conversation},'user','user:{user_id}',{user_id},'Historical purchase refund')"
        ),
    );
    PgSupportRefunds::new(pool.clone())
        .prepare_once(
            digest,
            user_id,
            buyer.purchase.get(),
            conversation,
            &generate_session_token(),
            "Historical purchase refund",
        )
        .await
        .unwrap()
}

async fn step_up(
    pool: &sqlx::PgPool,
    moderator: i64,
    digest: &[u8; 32],
    request_id: i64,
    reason: &str,
) -> String {
    let token = generate_session_token();
    let hash: [u8; 32] = Sha256::digest(token.as_bytes()).into();
    let payload = approval_step_up_payload_digest(moderator, request_id, 1, reason);
    let updated = sqlx::query(
        "UPDATE sessions SET step_up_proof_hash=$3,
           step_up_scope='finance.refund.approve.v1',step_up_resource_id=$4,
           step_up_revision=1,step_up_payload_digest=$5,
           step_up_issued_at=statement_timestamp(),
           step_up_expires_at=statement_timestamp()+INTERVAL '5 minutes'
         WHERE user_id=$1 AND token_hash=$2 AND revoked_at IS NULL",
    )
    .bind(moderator)
    .bind(digest.as_slice())
    .bind(hash.as_slice())
    .bind(request_id)
    .bind(payload.as_slice())
    .execute(pool)
    .await
    .unwrap();
    assert_eq!(updated.rows_affected(), 1);
    token
}

pub(super) async fn verify(
    fixture: &Fixture<'_>,
    pool: &sqlx::PgPool,
    old: &Buyer,
    new: &Buyer,
) {
    let (moderator, token) = user(
        &PgAccounts::from_pool(pool.clone()),
        "drop-u-history-refund-admin@tor-ci.example",
    )
    .await;
    let digest = session_token_digest(&token);
    pg(
        fixture.url,
        &format!(
            "INSERT INTO account_roles(user_id,role,is_active)
             VALUES({moderator},'administrator',true)"
        ),
    );
    let request_id = prepare(fixture, pool, old, &digest).await;
    let reason = "Approved historical support refund";
    let proof = step_up(pool, moderator, &digest, request_id, reason).await;
    let refunds = PgDirectRefundApprovals::new(pool.clone());
    let result = refunds
        .approve_once(moderator, &digest, &proof, request_id, 1, reason)
        .await
        .unwrap();
    assert!(!result.replayed);
    assert_eq!(result.purchase_id, old.purchase.get());
    assert_eq!(result.credited_minor, 175);
    let replay = refunds
        .approve_once(moderator, &digest, &proof, request_id, 1, reason)
        .await
        .unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.purchase_id, result.purchase_id);
    assert_eq!(replay.credited_minor, result.credited_minor);
    assert_finance(fixture, old, new);
    assert_revoked(fixture, pool, old).await;
    assert_text(fixture, pool, new, V2).await;
    pg(
        fixture.url,
        &format!("UPDATE account_roles SET is_active=false WHERE user_id={moderator} AND role='administrator'"),
    );
}

fn assert_finance(fixture: &Fixture<'_>, old: &Buyer, new: &Buyer) {
    let purchase = old.purchase.get();
    let buyer = old.actor.user_id.get();
    let other = new.actor.user_id.get();
    assert_eq!(
        pg(
            fixture.url,
            &format!(
                "SELECT balance_minor FROM reader_wallet_accounts WHERE user_id={buyer}"
            ),
        ),
        "600"
    );
    assert_eq!(
        pg(
            fixture.url,
            &format!(
                "SELECT amount_minor,platform_reversal_minor,creator_reversal_minor
                 FROM finance_direct_refund_postings WHERE purchase_id={purchase}"
            ),
        ),
        "175|35|140"
    );
    assert_eq!(
        scalar(
            fixture.url,
            &format!(
                "SELECT count(*) FROM reader_wallet_entries
                 WHERE purchase_id={purchase} AND kind='chapter_refund'"
            ),
        ),
        1
    );
    assert_eq!(
        scalar(
            fixture.url,
            &format!("SELECT balance_minor FROM reader_wallet_accounts WHERE user_id={other}"),
        ),
        425
    );
}

pub(super) async fn assert_revoked(fixture: &Fixture<'_>, pool: &sqlx::PgPool, buyer: &Buyer) {
    assert!(matches!(
        read_paid_encrypted_chapter_source(
            &PgDirectEntitlements::new(pool.clone()),
            &PgPaidStorage::new(pool.clone()),
            &fixture.tariff_source,
            buyer.actor,
            buyer.pinned.chapter_id,
            Some(buyer.purchase),
        )
        .await,
        Err(DeliveryError::Denied)
    ));
    let app =
        tor_web::with_paid_verified_asset_source(fixture.base.clone(), fixture.source.clone());
    let body = json!({"purchase_id":buyer.purchase.wire()}).to_string();
    denied(
        request(&app, buyer.pinned, &buyer.token, &body, ACCEPT, IMAGE).await,
        StatusCode::FORBIDDEN,
    )
    .await;
}
