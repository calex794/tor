//! Real D financial support refund against the historical V1 purchase.
//! Actual A-owned password-bound administrator step-up in the disposable fixture.
use super::*;
use tor_accounts::services::security::verify_password_for_step_up;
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
    catalog: &PgCatalog,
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
    PgSupportRefunds::new(catalog.pool())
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
    fixture: &Fixture<'_>,
    catalog: &PgCatalog,
    moderator: i64,
    digest: &[u8; 32],
    request_id: i64,
    reason: &str,
) -> String {
    let hash = pg(
        fixture.url,
        &format!("SELECT password_hash FROM users WHERE id={moderator}"),
    );
    let password =
        verify_password_for_step_up("S034RealStorageE2EPassword2026", &hash).unwrap();
    let payload = approval_step_up_payload_digest(moderator, request_id, 1, reason);
    PgAccounts::from_pool(catalog.pool())
        .issue_administrator_refund_step_up(
            moderator,
            digest,
            &password,
            request_id,
            1,
            &payload,
        )
        .await
        .unwrap()
}

struct AdminCleanup<'a> {
    url: &'a str,
    actor: i64,
}

impl Drop for AdminCleanup<'_> {
    fn drop(&mut self) {
        pg(
            self.url,
            &format!(
                "UPDATE account_roles SET is_active=FALSE
                 WHERE user_id={} AND role='administrator'",
                self.actor
            ),
        );
    }
}

pub(super) async fn verify(fixture: &Fixture<'_>, catalog: &PgCatalog, old: &Buyer, new: &Buyer) {
    let (moderator, token) = user(
        &PgAccounts::from_pool(catalog.pool()),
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
    let _cleanup = AdminCleanup {
        url: fixture.url,
        actor: moderator,
    };
    let request_id = prepare(fixture, catalog, old, &digest).await;
    let reason = "Approved historical support refund";
    let proof = step_up(fixture, catalog, moderator, &digest, request_id, reason).await;
    let refunds = PgDirectRefundApprovals::new(catalog.pool());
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
    assert_revoked(fixture, catalog, old).await;
    assert_text(fixture, catalog, new, V2).await;
}

fn assert_finance(fixture: &Fixture<'_>, old: &Buyer, new: &Buyer) {
    let purchase = old.purchase.get();
    let buyer = old.actor.user_id.get();
    let other = new.actor.user_id.get();
    assert_eq!(
        pg(
            fixture.url,
            &format!("SELECT balance_minor FROM reader_wallet_accounts WHERE user_id={buyer}"),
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

pub(super) async fn assert_revoked(fixture: &Fixture<'_>, catalog: &PgCatalog, buyer: &Buyer) {
    assert!(matches!(
        read_paid_encrypted_chapter_source(
            &PgDirectEntitlements::new(catalog.pool()),
            &PgPaidStorage::new(catalog.pool()),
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
