use super::{
    chapter, fixture, no_partial, BatchCheckoutError, CheckoutError, PgCheckout, PositiveId,
};
use tor_commerce::domain::{
    batch_checkout::BatchPurchaseCommand,
    batch_volume_discount::VolumeDiscountScope,
    money::{IdempotencyKey, WalletId},
};

#[tokio::test]
#[ignore = "requires disposable PostgreSQL tor_ci"]
async fn d_s035_volume_preview_binds_eligible_editions_and_config_without_debit() {
    let original_balance = 10_000;
    let f = fixture("volume_quote", original_balance).await;
    let checkout = PgCheckout::new(f.pool.clone());
    let buyer = PositiveId::new(f.buyer).unwrap();
    let book = PositiveId::new(f.book).unwrap();
    let owner: i64 = sqlx::query_scalar("SELECT owner_user_id FROM books WHERE id=$1")
        .bind(f.book)
        .fetch_one(&f.pool)
        .await
        .unwrap();
    let owner = PositiveId::new(owner).unwrap();
    let mut selected: Vec<_> = f
        .offers
        .iter()
        .map(|offer| offer.edition.chapter_id.get())
        .collect();
    for number in 4..=10 {
        let offer = chapter(&f.pool, f.book, number, 100).await;
        selected.push(offer.edition.chapter_id.get());
    }

    let inactive = checkout
        .preview_batch_volume_discount(buyer, book, &selected)
        .await
        .unwrap();
    assert_eq!(inactive.quote.total.get(), 1300);
    assert_eq!((inactive.book_revision, inactive.account_revision), (0, 0));
    assert_eq!(inactive.book_owner, Some(owner));
    assert_eq!(
        checkout
            .preview_batch_volume_discount(owner, book, &selected)
            .await,
        Err(BatchCheckoutError::Checkout(CheckoutError::Inaccessible))
    );
    let mut unavailable = selected.clone();
    unavailable[9] = i64::MAX;
    assert_eq!(
        checkout
            .preview_batch_volume_discount(buyer, book, &unavailable)
            .await,
        Err(BatchCheckoutError::Checkout(CheckoutError::Inaccessible))
    );
    sqlx::query(
        "INSERT INTO author_chapter_price_defaults
             (user_id,batch_discount_percent,batch_discount_revision) VALUES($1,17,1)",
    )
    .bind(owner.get())
    .execute(&f.pool)
    .await
    .unwrap();
    let inherited = checkout
        .preview_batch_volume_discount(buyer, book, &selected)
        .await
        .unwrap();
    assert_eq!(
        inherited.quote.applied_policy.unwrap().scope(),
        VolumeDiscountScope::Account(owner)
    );
    assert_eq!(
        (inherited.quote.discount.get(), inherited.quote.total.get()),
        (221, 1079)
    );
    assert_eq!(
        (inherited.book_revision, inherited.account_revision),
        (0, 1)
    );
    let nine = checkout
        .preview_batch_volume_discount(buyer, book, &selected[..9])
        .await
        .unwrap();
    assert_eq!(nine.quote.discount.get(), 0);
    assert_eq!(nine.quote.applied_policy, None);
    sqlx::query(
        "UPDATE books SET batch_discount_override_percent=0,batch_discount_revision=1 WHERE id=$1",
    )
    .bind(book.get())
    .execute(&f.pool)
    .await
    .unwrap();
    let disabled = checkout
        .preview_batch_volume_discount(buyer, book, &selected)
        .await
        .unwrap();
    assert_eq!(disabled.quote.total.get(), 1300);
    assert_eq!((disabled.book_revision, disabled.account_revision), (1, 1));
    sqlx::query(
        "UPDATE books SET batch_discount_override_percent=NULL,batch_discount_revision=2 WHERE id=$1",
    )
    .bind(book.get())
    .execute(&f.pool)
    .await
    .unwrap();
    let same_price_new_revision = checkout
        .preview_batch_volume_discount(buyer, book, &selected)
        .await
        .unwrap();
    assert_eq!(same_price_new_revision.quote, inherited.quote);
    assert_ne!(same_price_new_revision, inherited);
    no_partial(&f, original_balance).await;
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL tor_ci"]
async fn d_s035_volume_checkout_rechecks_policy_and_posts_exact_net_once() {
    let original_balance = 10_000;
    let f = fixture("volume_settlement", original_balance).await;
    let disabled = PgCheckout::new(f.pool.clone()).with_creator_posting(true);
    let checkout = disabled.clone().with_batch_volume_discount(true);
    let buyer = PositiveId::new(f.buyer).unwrap();
    let book = PositiveId::new(f.book).unwrap();
    let mut selected: Vec<_> = f
        .offers
        .iter()
        .map(|offer| offer.edition.chapter_id.get())
        .collect();
    for number in 4..=10 {
        let offer = chapter(&f.pool, f.book, number, 100).await;
        selected.push(offer.edition.chapter_id.get());
    }
    sqlx::query(
        "UPDATE books SET batch_discount_override_percent=17,batch_discount_revision=1 WHERE id=$1",
    )
    .bind(book.get())
    .execute(&f.pool)
    .await
    .unwrap();
    super::volume_refund::seed_approved_terms(&f).await;
    let key = IdempotencyKey::parse(&format!("{}8", "J".repeat(42))).unwrap();
    let build = |preview| {
        BatchPurchaseCommand::from_volume_preview(
            buyer,
            WalletId::new(f.buyer).unwrap(),
            preview,
            key.clone(),
        )
        .unwrap()
    };
    let original = checkout
        .preview_batch_volume_discount(buyer, book, &selected)
        .await
        .unwrap();
    let stale = build(original.clone());
    assert_eq!(
        disabled.checkout_batch_once(&stale).await,
        Err(BatchCheckoutError::Checkout(CheckoutError::StaleOffer))
    );
    no_partial(&f, original_balance).await;
    sqlx::query("UPDATE books SET batch_discount_revision=2 WHERE id=$1")
        .bind(book.get())
        .execute(&f.pool)
        .await
        .unwrap();
    let fresh = checkout
        .preview_batch_volume_discount(buyer, book, &selected)
        .await
        .unwrap();
    assert_eq!(original.quote.lines, fresh.quote.lines);
    assert_eq!(original.quote.total, fresh.quote.total);
    assert_ne!(original.quote.applied_policy, fresh.quote.applied_policy);
    assert_ne!(original.book_revision, fresh.book_revision);
    assert_eq!(
        checkout.checkout_batch_once(&stale).await,
        Err(BatchCheckoutError::Checkout(CheckoutError::StaleOffer))
    );
    no_partial(&f, original_balance).await;
    let reviewed = build(fresh.clone());
    assert_ne!(reviewed.request_sha256(), stale.request_sha256());
    let (a, b) = tokio::join!(
        checkout.checkout_batch_once(&reviewed),
        checkout.checkout_batch_once(&reviewed),
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_ne!(a.replayed, b.replayed);
    assert_eq!(a.purchases.len(), 10);
    assert_eq!((a.total.get(), b.total.get()), (1079, 1079));
    assert_eq!(
        (a.balance_after.get(), b.balance_after.get()),
        (original_balance - 1079, original_balance - 1079)
    );
    assert_eq!(
        checkout.checkout_batch_once(&stale).await,
        Err(BatchCheckoutError::Checkout(
            CheckoutError::DuplicateKeyDifferentRequest
        ))
    );
    let replay = disabled.checkout_batch_once(&reviewed).await.unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.total.get(), 1079);
    let evidence: (i64, i64, i64, i16) = sqlx::query_as(
        "SELECT volume_list_total_minor,volume_paid_total_minor,volume_book_revision,volume_percent
         FROM chapter_batch_commands WHERE user_id=$1",
    )
    .bind(f.buyer)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(evidence, (1300, 1079, 2, 17));
    let snapshots: Vec<(i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT p.version_id,i.volume_list_price_minor,p.amount_minor,s.gross_amount_minor
         FROM chapter_batch_items i JOIN chapter_purchase_facts p ON p.id=i.purchase_id
         JOIN chapter_purchase_share_snapshots s ON s.purchase_id=p.id
         WHERE i.user_id=$1 ORDER BY i.position",
    )
    .bind(f.buyer)
    .fetch_all(&f.pool)
    .await
    .unwrap();
    let expected: Vec<_> = fresh
        .quote
        .lines
        .iter()
        .map(|line| {
            (
                line.edition.version_id.get(),
                line.list_price.get(),
                line.charge.get(),
                line.charge.get(),
            )
        })
        .collect();
    assert_eq!(snapshots, expected);
    let wallet: (i64, i64) = sqlx::query_as(
        "SELECT count(*),sum(delta_minor)::bigint FROM reader_wallet_entries
         WHERE user_id=$1 AND kind='chapter_purchase'",
    )
    .bind(f.buyer)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(wallet, (10, -1079));
    super::volume_refund::prove_refund(
        &f,
        a.purchases[0].purchase_id.get(),
        snapshots[0].2,
        original_balance - 1079,
    )
    .await;
}

// STATE-02: actual debit and quote, not merely an isolated SQL predicate.
#[tokio::test]
#[ignore = "requires disposable PostgreSQL tor_ci"]
async fn state02_pending_deletion_direct_purchases_keep_discovery_closed() {
    use tor_commerce::domain::money::{CheckoutRepository, PurchaseCommand};

    let f = fixture("state02_pending_direct", 1_000).await;
    let checkout = PgCheckout::new(f.pool.clone());
    let actor = PositiveId::new(f.buyer).unwrap();
    let book = PositiveId::new(f.book).unwrap();
    let single = PurchaseCommand::new(
        actor,
        WalletId::new(f.buyer).unwrap(),
        f.offers[0].edition,
        f.offers[0].expected_price,
        IdempotencyKey::parse(&format!("{}8", "J".repeat(42))).unwrap(),
    )
    .unwrap();
    let batch = super::command(f.buyer, &f.offers[1..3], 'K');
    let selected: Vec<i64> = f.offers[1..3]
        .iter()
        .map(|offer| offer.edition.chapter_id.get())
        .collect();
    sqlx::query(
        "UPDATE books SET visibility='draft',lifecycle_status='pending_deletion',
         lifecycle_revision=2 WHERE id=$1",
    )
    .bind(f.book)
    .execute(&f.pool)
    .await
    .unwrap();
    assert_eq!(
        checkout.checkout_once(&single).await,
        Err(CheckoutError::Inaccessible)
    );
    assert_eq!(
        checkout.checkout_batch_once(&batch).await,
        Err(BatchCheckoutError::Checkout(CheckoutError::Inaccessible))
    );
    no_partial(&f, 1_000).await;

    sqlx::query(
        "INSERT INTO book_ordinary_deletion_requests
         (book_id,request_revision,owner_user_id,previous_lifecycle_status,previous_visibility)
         SELECT id,2,owner_user_id,'in_progress','public' FROM books WHERE id=$1",
    )
    .bind(f.book)
    .execute(&f.pool)
    .await
    .unwrap();
    for restriction in ["hidden", "blocked"] {
        sqlx::query("UPDATE books SET visibility_status=$2 WHERE id=$1")
            .bind(f.book)
            .bind(restriction)
            .execute(&f.pool)
            .await
            .unwrap();
        assert_eq!(
            checkout.checkout_once(&single).await,
            Err(CheckoutError::Inaccessible)
        );
        assert_eq!(
            checkout.checkout_batch_once(&batch).await,
            Err(BatchCheckoutError::Checkout(CheckoutError::Inaccessible))
        );
        assert!(
            checkout
                .selectable_batch_offers(f.buyer, f.book)
                .await
                .unwrap()
                .is_empty()
        );
        no_partial(&f, 1_000).await;
    }
    sqlx::query("UPDATE books SET visibility_status='active',admin_hold=TRUE WHERE id=$1")
        .bind(f.book)
        .execute(&f.pool)
        .await
        .unwrap();
    assert_eq!(
        checkout.checkout_once(&single).await,
        Err(CheckoutError::Inaccessible)
    );
    sqlx::query("UPDATE books SET admin_hold=FALSE,access_level='adult' WHERE id=$1")
        .bind(f.book)
        .execute(&f.pool)
        .await
        .unwrap();
    assert_eq!(
        checkout.checkout_batch_once(&batch).await,
        Err(BatchCheckoutError::Checkout(CheckoutError::Inaccessible))
    );
    no_partial(&f, 1_000).await;
    sqlx::query("UPDATE books SET access_level='basic' WHERE id=$1")
        .bind(f.book)
        .execute(&f.pool)
        .await
        .unwrap();
    assert_eq!(
        checkout
            .selectable_batch_offers(f.buyer, f.book)
            .await
            .unwrap()
            .len(),
        3
    );
    let quote = checkout
        .preview_batch_volume_discount(actor, book, &selected)
        .await
        .unwrap();
    assert_eq!(quote.quote.total.get(), 500);
    no_partial(&f, 1_000).await;
    let bought = checkout.checkout_once(&single).await.unwrap();
    let bought_batch = checkout.checkout_batch_once(&batch).await.unwrap();
    assert_eq!(bought_batch.balance_after.get(), 400);
    assert_eq!(super::count(&f.pool, f.buyer, "purchase").await, 3);

    let state: (String, String) =
        sqlx::query_as("SELECT visibility,lifecycle_status FROM books WHERE id=$1")
            .bind(f.book)
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(state, ("draft".into(), "pending_deletion".into()));

    let fourth = chapter(&f.pool, f.book, 4, 100).await;
    let fifth = chapter(&f.pool, f.book, 5, 100).await;
    sqlx::query(
        "UPDATE books SET lifecycle_status='ordinary_deleted',lifecycle_revision=3,
         ordinary_deleted_at=clock_timestamp() WHERE id=$1",
    )
    .bind(f.book)
    .execute(&f.pool)
    .await
    .unwrap();
    let fresh = PurchaseCommand::new(
        actor,
        WalletId::new(f.buyer).unwrap(),
        fourth.edition,
        fourth.expected_price,
        IdempotencyKey::parse(&format!("{}8", "L".repeat(42))).unwrap(),
    )
    .unwrap();
    let fresh_batch = super::command(f.buyer, &[fourth, fifth], 'M');
    assert_eq!(
        checkout.checkout_once(&fresh).await,
        Err(CheckoutError::Inaccessible)
    );
    assert_eq!(
        checkout.checkout_batch_once(&fresh_batch).await,
        Err(BatchCheckoutError::Checkout(CheckoutError::Inaccessible))
    );
    assert_eq!(super::balance(&f.pool, f.buyer).await, 400);
    assert_eq!(super::count(&f.pool, f.buyer, "purchase").await, 3);
    assert!(checkout.checkout_once(&single).await.unwrap().replayed);
    assert!(checkout.checkout_batch_once(&batch).await.unwrap().replayed);
    let retained: bool =
        sqlx::query_scalar("SELECT tor_purchase_version_readable($1,$2,$3,$4)")
            .bind(f.buyer)
            .bind(bought.purchase_id.get())
            .bind(f.offers[0].edition.chapter_id.get())
            .bind(f.offers[0].edition.version_id.get())
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert!(retained);
    f.pool.close().await;
}
