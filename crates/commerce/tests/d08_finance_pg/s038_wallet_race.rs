//! Concurrent S038 payout and D-02 checkout regression on disposable PostgreSQL.
use super::*;

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn s038_concurrent_checkout_and_payout_reservation_have_one_winner() {
    let f = fixture("s038_checkout_reservation_race").await;
    publish_terms(&f, "ci-s038-payout-race-v1", 2000).await;
    sqlx::query(
        "INSERT INTO book_members(book_id,user_id,role,is_active)
         VALUES($1,$2,'translator',true)",
    )
    .bind(f.book)
    .bind(f.buyer)
    .execute(&f.pool)
    .await
    .unwrap();
    let finance = PgCreatorFinance::new(f.pool.clone());
    let checkout = PgCheckout::new(f.pool.clone()).with_creator_posting(true);
    let key = IdempotencyKey::parse(&format!("{}8", "Q".repeat(42))).unwrap();
    let command = buy_one(&f, f.offers[0], 'R');

    // The buyer's 1000 cannot satisfy BOTH a 900 pending reservation
    // and a 250 purchase. In particular, FK KEY SHARE on users must not
    // deadlock against the wallet trigger's non-key users row lock.
    let (reservation, purchase) = tokio::time::timeout(std::time::Duration::from_secs(25), async {
        tokio::join!(
            finance.reserve_once(f.buyer, 900, &key),
            checkout.checkout_once(&command)
        )
    })
    .await
    .expect("payout-vs-checkout deadlock");
    assert_eq!(
        reservation.is_ok() as u8 + purchase.is_ok() as u8,
        1,
        "exactly one use of shared funds can succeed: reservation={reservation:?}, purchase={purchase:?}"
    );
    if reservation.is_ok() {
        assert_eq!(purchase, Err(CheckoutError::InsufficientBalance));
        assert_eq!(balance(&f).await, 1000);
        assert_eq!(finance.totals(f.buyer).await.unwrap().reserved_minor, 900);
    } else {
        assert_eq!(reservation, Err(CreatorFinanceError::Insufficient));
        assert!(purchase.is_ok());
        assert_eq!(balance(&f).await, 750);
        assert_eq!(finance.totals(f.buyer).await.unwrap().reserved_minor, 0);
    }
    assert_eq!(
        finance.totals(f.buyer).await.unwrap().available_minor,
        if reservation.is_ok() { 100 } else { 750 }
    );
    f.pool.close().await;
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn owner_card_income_is_recipient_scoped_and_excludes_platform_share() {
    let f = fixture("owner_card_income").await;
    publish_terms(&f, "ci-owner-card-v1", 2000).await;
    let finance = PgCreatorFinance::new(f.pool.clone());
    assert!(!finance.has_book_earning_history(f.owner).await.unwrap());
    assert!(!finance.has_book_earning_history(f.buyer).await.unwrap());
    let mut owner_digest = [81_u8; 32];
    let mut buyer_digest = [82_u8; 32];
    owner_digest[..8].copy_from_slice(&f.owner.to_be_bytes());
    buyer_digest[..8].copy_from_slice(&f.buyer.to_be_bytes());
    for (actor, digest) in [(f.owner, owner_digest), (f.buyer, buyer_digest)] {
        sqlx::query("INSERT INTO sessions(token_hash,user_id,expires_at) VALUES($1,$2,now()+interval '1 hour')")
            .bind(digest.as_slice()).bind(actor).execute(&f.pool).await.unwrap();
    }
    assert_eq!(finance.reader_wallet_balance(f.buyer, &buyer_digest).await.unwrap(), Some(1000));
    assert_eq!(finance.reader_wallet_balance(f.owner, &buyer_digest).await.unwrap(), None);
    assert!(finance.overview_income(f.owner, &owner_digest, 7).await.unwrap().is_none());
    let zero = finance.owner_card_income(f.owner, &[f.book]).await.unwrap();
    assert_eq!(zero[&f.book].today_minor, 0);
    assert_eq!(zero[&f.book].month_minor, 0);
    PgCheckout::new(f.pool.clone())
        .with_creator_posting(true)
        .checkout_once(&buy_one(&f, f.offers[0], 'T'))
        .await
        .unwrap();
    assert!(finance.has_book_earning_history(f.owner).await.unwrap());
    assert!(!finance.has_book_earning_history(f.buyer).await.unwrap());
    let income = finance.owner_card_income(f.owner, &[f.book]).await.unwrap();
    // The buyer paid 250 minor units, but only 200 were posted to the owner.
    assert_eq!(income[&f.book].today_minor, 200);
    assert_eq!(income[&f.book].month_minor, 200);
    for days in [7,14,30,90] {
        let summary = finance.overview_income(f.owner, &owner_digest, days).await.unwrap().unwrap();
        assert_eq!(summary.today_minor, income[&f.book].today_minor);
        assert_eq!(summary.month_minor, income[&f.book].month_minor);
        assert_eq!(summary.daily.len(), usize::from(days));
        assert_eq!(summary.daily.last().unwrap().1, 200);
    }
    assert_eq!(finance.reader_wallet_balance(f.buyer, &buyer_digest).await.unwrap(), Some(750));
    assert!(finance.overview_income(f.buyer, &buyer_digest, 7).await.unwrap().is_none());
    assert!(finance.overview_income(f.owner, &buyer_digest, 7).await.unwrap().is_none());
    let ranked = finance
        .owner_order_income(f.owner, &[f.book])
        .await
        .unwrap();
    assert_eq!(ranked.get(&f.book), Some(&income[&f.book].month_minor));
    assert!(finance
        .owner_order_income(f.buyer, &[f.book])
        .await
        .unwrap()
        .is_empty());
    assert!(finance
        .owner_card_income(f.buyer, &[f.book])
        .await
        .unwrap()
        .is_empty());
    let own = finance
        .workspace_card_income(f.owner, &[f.book])
        .await
        .unwrap();
    assert_eq!(own, income);
    assert!(finance
        .workspace_card_income(f.buyer, &[f.book])
        .await
        .unwrap()
        .is_empty());
    sqlx::query(
        "INSERT INTO book_members(book_id,user_id,role,is_active,share_percent)
         VALUES($1,$2,'translator',true,0)",
    )
    .bind(f.book)
    .bind(f.buyer)
    .execute(&f.pool)
    .await
    .unwrap();
    // Membership alone is not income. The buyer's payment and the owner's
    // earnings must never turn into the participant's reported income.
    assert!(finance
        .workspace_card_income(f.buyer, &[f.book])
        .await
        .unwrap()
        .is_empty());
    assert!(finance
        .workspace_order_income(f.buyer, &[f.book])
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        finance.owner_card_income(f.owner, &[f.book, f.book]).await,
        Err(CreatorFinanceError::Invalid)
    );
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(f.book)
        .execute(&f.pool)
        .await
        .unwrap();
    assert!(finance.workspace_card_income(f.owner, &[f.book]).await.unwrap().is_empty());
    let history = finance.overview_income(f.owner, &owner_digest, 30).await.unwrap().unwrap();
    assert_eq!(history.month_minor, 200);
    sqlx::query("UPDATE sessions SET revoked_at=now() WHERE token_hash=$1")
        .bind(owner_digest.as_slice())
        .execute(&f.pool)
        .await
        .unwrap();
    assert!(finance.overview_income(f.owner, &owner_digest, 30).await.unwrap().is_none());
    assert_eq!(finance.reader_wallet_balance(f.owner, &owner_digest).await.unwrap(), None);
    f.pool.close().await;
}
