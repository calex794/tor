use super::{
    chapter, fixture, no_partial, BatchCheckoutError, CheckoutError, PgCheckout, PositiveId,
};
use tor_commerce::domain::batch_volume_discount::VolumeDiscountScope;

#[tokio::test]
#[ignore = "requires disposable PostgreSQL tor_ci"]
async fn enot_volume_preview_reads_eligible_exact_editions_and_binds_config_without_debit() {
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
