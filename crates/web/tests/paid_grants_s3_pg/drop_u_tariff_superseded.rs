//! DROP-U2d3b: actual author edit, two purchases pinned to different
//! editions, actual tariff changes, and an independently reversed purchase.
use super::*;
use tor_books::repositories::paid_storage::TariffCandidate;
use tor_contracts::paid_delivery::{Actor, ChapterVersionPort, DeliveryError};
use tor_reading::services::paid_delivery::read_paid_encrypted_chapter_source;
use tor_web::{paid_author_publish::switch_verified_manual_tariff, PgPaidAuthorPublisher};

#[path = "drop_u_tariff_superseded_refund.rs"]
mod refund;

const V2: &str = "New paid edition after a genuine author edit";

struct Buyer {
    actor: Actor,
    token: String,
    purchase: PositiveId,
    pinned: ChapterVersionRef,
}

async fn buy(
    url: &str,
    catalog: &PgCatalog,
    email: &str,
    pinned: ChapterVersionRef,
    finance: bool,
) -> Buyer {
    let (id, token) = user(&PgAccounts::from_pool(catalog.pool()), email).await;
    pg(
        url,
        &format!(
            "INSERT INTO reader_wallet_accounts(user_id,balance_minor,currency)
             VALUES({id},600,'RUB')"
        ),
    );
    let actor = Actor {
        user_id: PositiveId::new(id).unwrap(),
    };
    let receipt = PgCheckout::new(catalog.pool())
        .with_creator_posting(finance)
        .checkout_once(
            &PurchaseCommand::new(
                actor.user_id,
                WalletId::new(id).unwrap(),
                pinned,
                MoneyMinor::new(175).unwrap(),
                IdempotencyKey::parse(&generate_session_token()).unwrap(),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(receipt.pinned, pinned);
    assert_eq!(receipt.balance_after.get(), 425);
    Buyer {
        actor,
        token,
        purchase: PositiveId::new(receipt.purchase_id.get()).unwrap(),
        pinned,
    }
}

async fn assert_text(fixture: &Fixture<'_>, catalog: &PgCatalog, buyer: &Buyer, expected: &str) {
    let actual = read_paid_encrypted_chapter_source(
        &PgDirectEntitlements::new(catalog.pool()),
        &PgPaidStorage::new(catalog.pool()),
        &fixture.tariff_source,
        buyer.actor,
        buyer.pinned.chapter_id,
        Some(buyer.purchase),
    )
    .await
    .unwrap();
    assert_eq!(actual.pinned, buyer.pinned);
    assert_eq!(actual.text, expected);
}

async fn edit(
    fixture: &Fixture<'_>,
    store: &S3PrivateStore,
    kek: &Arc<ContentKek>,
    books: &PgPaidStorage,
) -> TariffCandidate {
    let chapter = fixture.pinned.chapter_id.get();
    let revision = scalar(
        fixture.url,
        &format!("SELECT edit_revision FROM chapters WHERE id={chapter}"),
    );
    let catalog = PgCatalog::connect(fixture.url).await.unwrap();
    let publisher = PgPaidAuthorPublisher::new(
        catalog,
        store.clone(),
        Arc::new(ContentKeyring::v1_only(kek.clone())),
        STORE.to_owned(),
    )
    .unwrap();
    let entry = save_chapter(SaveChapterRequest {
        book_id: fixture.book as u64,
        chapter_id: Some(chapter as u64),
        number: 1,
        expected_revision: revision,
        title: "Paid illustrated edition",
        body: V2,
        access: "paid",
        price_amount: 175,
        command_key: &generate_session_token(),
    })
    .unwrap();
    publisher
        .publish_edit_bodyless(fixture.owner, &entry)
        .await
        .unwrap();
    let version = scalar(
        fixture.url,
        &format!("SELECT version_id FROM chapter_publications WHERE chapter_id={chapter}"),
    );
    let pinned = ChapterVersionRef {
        version_id: PositiveId::new(version).unwrap(),
        ..fixture.pinned
    };
    assert_ne!(pinned, fixture.pinned);
    books
        .inspect_owned_tariff_candidate(fixture.owner, fixture.book, pinned)
        .await
        .unwrap()
        .unwrap()
}

async fn change(
    fixture: &Fixture<'_>,
    books: &PgPaidStorage,
    before: &TariffCandidate,
    price: i64,
) -> TariffCandidate {
    let key = generate_session_token();
    switch_verified_manual_tariff(
        books,
        &fixture.tariff_source,
        ManualTariffChange {
            actor: fixture.owner,
            book: fixture.book,
            expected: before,
            new_price: price,
            command_key: &key,
        },
    )
    .await
    .unwrap();
    let mut expected = before.clone();
    expected.price_amount = price;
    expected.chapter_revision += 1;
    let actual = books
        .inspect_owned_tariff_candidate(fixture.owner, fixture.book, before.pinned)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(actual, expected);
    actual
}

async fn assert_images(fixture: &Fixture<'_>, old: &Buyer, new: &Buyer) {
    let app =
        tor_web::with_paid_verified_asset_source(fixture.base.clone(), fixture.source.clone());
    let old_body = json!({"purchase_id":old.purchase.wire()}).to_string();
    let new_body = json!({"purchase_id":new.purchase.wire()}).to_string();
    exact(
        request(&app, old.pinned, &old.token, &old_body, ACCEPT, IMAGE).await,
        old.pinned,
    )
    .await;
    denied(
        request(&app, new.pinned, &old.token, &old_body, ACCEPT, IMAGE).await,
        StatusCode::CONFLICT,
    )
    .await;
    denied(
        request(&app, old.pinned, &new.token, &new_body, ACCEPT, IMAGE).await,
        StatusCode::CONFLICT,
    )
    .await;
    denied(
        request(&app, old.pinned, &new.token, &old_body, ACCEPT, IMAGE).await,
        StatusCode::FORBIDDEN,
    )
    .await;
}

pub(super) async fn verify(fixture: &Fixture<'_>, store: &S3PrivateStore, kek: &Arc<ContentKek>) {
    let catalog = PgCatalog::connect(fixture.url).await.unwrap();
    let books = PgPaidStorage::new(catalog.pool());
    refund::terms(fixture);
    let old = buy(
        fixture.url,
        &catalog,
        "drop-u-superseded-v1@tor-ci.example",
        fixture.pinned,
        true,
    )
    .await;
    let original = books.encrypted_chapter(old.pinned).await.unwrap().unwrap();
    assert_text(fixture, &catalog, &old, MARKDOWN).await;
    let latest = edit(fixture, store, kek, &books).await;
    let new = buy(
        fixture.url,
        &catalog,
        "drop-u-superseded-v2@tor-ci.example",
        latest.pinned,
        false,
    )
    .await;
    let free = change(fixture, &books, &latest, 0).await;
    assert_eq!(
        books.encrypted_chapter(old.pinned).await.unwrap(),
        Some(original.clone())
    );
    assert_text(fixture, &catalog, &old, MARKDOWN).await;
    assert_text(fixture, &catalog, &new, V2).await;
    assert_images(fixture, &old, &new).await;
    Box::pin(browser::verify(
        fixture,
        &old.token,
        Some(old.purchase.get()),
    ))
    .await;
    let chapter = old.pinned.chapter_id.get();
    assert_eq!(
        scalar(
            fixture.url,
            &format!("SELECT count(*) FROM chapter_versions WHERE chapter_id={chapter}")
        ),
        2
    );
    println!("DROP_U_TARIFF_SUPERSEDED_PURCHASE_OK");
    refund::verify(fixture, &catalog, &old, &new).await;
    change(fixture, &books, &free, 175).await;
    assert_eq!(
        books.encrypted_chapter(old.pinned).await.unwrap(),
        Some(original)
    );
    assert_text(fixture, &catalog, &new, V2).await;
    refund::assert_revoked(fixture, &catalog, &old).await;
    println!("DROP_U_TARIFF_FINANCIAL_REFUND_OK");
}
