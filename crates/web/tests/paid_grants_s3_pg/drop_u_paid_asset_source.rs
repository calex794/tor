//! Real bodyless paid edition and raster, actual direct purchase and Layer
//! term. No mock membership or signed-URL downgrade in the server-source path.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use tor_books::{
    repositories::paid_storage::ManualTariffChange,
    services::authoring::{save_chapter, SaveChapterRequest},
};
use tor_commerce::{
    domain::{
        layers::LayerCheckoutCommand,
        money::{CheckoutRepository, IdempotencyKey, MoneyMinor, PurchaseCommand, WalletId},
    },
    repositories::{checkout::PgCheckout, layers::PgLayers},
};
use tor_contracts::paid_delivery::{
    EncryptedObjectRef, VerifiedAssetSource, VerifiedChapterSourcePort,
};
use tor_storage::repositories::paid_delivery::PgSelectedChapterSource;
use tor_web::paid_author_publish::switch_verified_illustrated_tariff;

#[path = "drop_u_paid_asset_browser.rs"]
mod browser;
#[path = "client_perf_paid_media_scale.rs"]
mod media_scale;
#[path = "drop_u_tariff_superseded.rs"]
mod superseded;

const IMAGE: &str = "a18bf0c4-2026-4050-8354-00000000d003";
const TEXT_OBJECT: &str = "a18bf0c4-2026-4050-8354-00000000d002";
const MARKDOWN: &str = concat!(
    "Paid image witness\n\n![Image](asset:a18bf0c4-2026-4050-8354-00000000d003)\n\n",
    "![External](https://evil.invalid/image.png)\n\n",
    "<script>globalThis.__paidImageXss=1</script>"
);
const ACCEPT: &str = "image/png, image/jpeg, image/webp";

struct Fixture<'a> {
    url: &'a str,
    base: &'a Router,
    source: Arc<dyn VerifiedAssetSourcePort>,
    text_source: Arc<dyn VerifiedChapterSourcePort>,
    tariff_source: PgSelectedChapterSource<S3PrivateStore>,
    pinned: ChapterVersionRef,
    owner: i64,
    book: i64,
}

async fn publish(
    url: &str,
    owner: i64,
    (registry, store, kek): (&PgStorageRegistry, &S3PrivateStore, &Arc<ContentKek>),
) -> (i64, ChapterVersionRef) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let books = PgPaidStorage::new(catalog.pool().clone());
    let book = scalar(
        url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:drop-u-paid-image','ru','Paid image source','public',{owner},'basic') RETURNING id"
        ),
    );
    let entry = save_chapter(SaveChapterRequest {
        book_id: book as u64,
        chapter_id: None,
        number: 1,
        expected_revision: 0,
        title: "Paid illustrated edition",
        body: MARKDOWN,
        access: "paid",
        price_amount: 175,
        command_key: &generate_session_token(),
    })
    .unwrap();
    let prepared = books
        .prepare_new_paid_chapter_bodyless(owner, &entry)
        .await
        .unwrap();
    let pinned = ChapterVersionRef {
        chapter_id: PositiveId::new(prepared.chapter_id).unwrap(),
        version_id: PositiveId::new(prepared.version_id).unwrap(),
    };
    let body = ObjectId::parse(TEXT_OBJECT).unwrap();
    let sealed = seal_chapter(pinned, body.clone(), MARKDOWN, kek).unwrap();
    let object = registry.reserve_pending(&sealed, kek, STORE).await.unwrap();
    let receipt = upload_and_verify(store, &object, &sealed.ciphertext)
        .await
        .unwrap();
    registry.mark_ready(&receipt).await.unwrap();
    let asset = ObjectId::parse(IMAGE).unwrap();
    let sealed = seal_asset(
        pinned,
        asset.clone(),
        &hex::decode(PNG).unwrap(),
        "image/png",
        kek,
    )
    .unwrap();
    let ring = ContentKeyring::v1_only(kek.clone());
    let object = registry
        .reserve_pending_asset(&sealed, &ring, STORE)
        .await
        .unwrap();
    let receipt = upload_and_verify(store, &object, &sealed.ciphertext)
        .await
        .unwrap();
    registry.mark_ready(&receipt).await.unwrap();
    PgPaidAssets::new(catalog.pool().clone())
        .attach_prepared(owner, pinned, 1, "image/png", &asset)
        .await
        .unwrap();
    books
        .attach_verified_and_publish_bodyless(
            owner,
            book,
            pinned,
            &body,
            PaidPublication::Publish {
                expected_current: None,
            },
            MARKDOWN,
        )
        .await
        .unwrap();
    (book, pinned)
}

async fn request(
    app: &Router,
    pinned: ChapterVersionRef,
    token: &str,
    body: &str,
    accept: &str,
    object: &str,
) -> Response {
    let csrf = generate_session_token();
    app.clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/v1/reader/chapters/{}/assets/{object}/delivery-grants",
                    pinned.chapter_id.get()
                ))
                .method("POST")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ACCEPT, accept)
                .header("x-tor-paid-version-id", pinned.version_id.wire())
                .header(header::ORIGIN, ORIGIN)
                .header("x-csrf-token", &csrf)
                .header(
                    header::COOKIE,
                    format!("tor-dev-session={token}; tor-dev-csrf={csrf}"),
                )
                .body(Body::from(body.to_owned()))
                .unwrap(),
        )
        .await
        .unwrap()
}

async fn exact(response: Response, pinned: ChapterVersionRef) {
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    assert_eq!(
        response.headers()["cross-origin-resource-policy"],
        "same-origin"
    );
    assert_eq!(
        response.headers()["x-tor-paid-version-id"],
        pinned.version_id.wire().as_str()
    );
    assert_eq!(response.headers()["x-tor-paid-object-id"], IMAGE);
    assert!(!response.headers().contains_key(header::LOCATION));
    assert_eq!(
        to_bytes(response.into_body(), 8 * 1024 * 1024)
            .await
            .unwrap()
            .as_ref(),
        hex::decode(PNG).unwrap().as_slice()
    );
}

async fn denied(response: Response, expected: StatusCode) {
    assert_eq!(response.status(), expected);
    assert!(to_bytes(response.into_body(), 8192)
        .await
        .unwrap()
        .is_empty());
}

#[derive(Clone, Copy)]
enum Revoke {
    Purchase(i64),
    Layer(i64),
}

struct RevokingImage {
    source: Arc<dyn VerifiedAssetSourcePort>,
    url: String,
    revoke: Revoke,
    calls: AtomicUsize,
}

#[async_trait::async_trait]
impl VerifiedAssetSourcePort for RevokingImage {
    async fn read_verified_free_edition_asset(
        &self,
        pinned: ChapterVersionRef,
        body: &ObjectId,
        encrypted: &EncryptedObjectRef,
    ) -> Result<VerifiedAssetSource, DeliveryError> {
        let image = self
            .source
            .read_verified_free_edition_asset(pinned, body, encrypted)
            .await?;
        assert_eq!(image.bytes, hex::decode(PNG).unwrap());
        let sql = match self.revoke {
            Revoke::Purchase(id) => format!(
                "INSERT INTO chapter_purchase_revocations(purchase_id,reversal_reference,reason)
                 VALUES({id},'ci:drop-u-paid-image-revoke:{id}','refund')"
            ),
            Revoke::Layer(id) => format!(
                "INSERT INTO commerce_layer_term_revocations(term_id,reason,reversal_reference)
                 VALUES({id},'legal_block','ci:drop-u-paid-image-layer-revoke:{id}')"
            ),
        };
        pg(&self.url, &sql);
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(image)
    }
}

async fn race(fixture: &Fixture<'_>, token: &str, body: &str, revoke: Revoke) {
    let source = Arc::new(RevokingImage {
        source: fixture.source.clone(),
        url: fixture.url.to_owned(),
        revoke,
        calls: AtomicUsize::new(0),
    });
    let app = tor_web::with_paid_verified_asset_source(fixture.base.clone(), source.clone());
    for _ in 0..2 {
        denied(
            request(&app, fixture.pinned, token, body, ACCEPT, IMAGE).await,
            StatusCode::FORBIDDEN,
        )
        .await;
        assert_eq!(source.calls.load(Ordering::SeqCst), 1);
    }
}

async fn direct(fixture: &Fixture<'_>) {
    let catalog = PgCatalog::connect(fixture.url).await.unwrap();
    let accounts = PgAccounts::from_pool(catalog.pool().clone());
    let (buyer, token) = user(&accounts, "drop-u-paid-image-buyer@tor-ci.example").await;
    let (_, outsider) = user(&accounts, "drop-u-paid-image-outsider@tor-ci.example").await;
    pg(
        fixture.url,
        &format!("INSERT INTO reader_wallet_accounts(user_id,balance_minor,currency) VALUES({buyer},600,'RUB')"),
    );
    let purchase = PgCheckout::new(catalog.pool().clone())
        .checkout_once(
            &PurchaseCommand::new(
                PositiveId::new(buyer).unwrap(),
                WalletId::new(buyer).unwrap(),
                fixture.pinned,
                MoneyMinor::new(175).unwrap(),
                IdempotencyKey::parse(&generate_session_token()).unwrap(),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    let id = purchase.purchase_id.get();
    let body = json!({"purchase_id": id.to_string()}).to_string();
    let app =
        tor_web::with_paid_verified_asset_source(fixture.base.clone(), fixture.source.clone());
    let pinned = fixture.pinned;
    denied(
        request(fixture.base, pinned, &token, &body, ACCEPT, IMAGE).await,
        StatusCode::NOT_FOUND,
    )
    .await;
    denied(
        request(&app, pinned, &outsider, &body, ACCEPT, IMAGE).await,
        StatusCode::FORBIDDEN,
    )
    .await;
    let wrong = ChapterVersionRef {
        version_id: PositiveId::new(pinned.version_id.get() + 1).unwrap(),
        ..pinned
    };
    denied(
        request(&app, wrong, &token, &body, ACCEPT, IMAGE).await,
        StatusCode::CONFLICT,
    )
    .await;
    denied(
        request(&app, pinned, &token, &body, ACCEPT, TEXT_OBJECT).await,
        StatusCode::NOT_FOUND,
    )
    .await;
    let exposure = || {
        scalar(
            fixture.url,
            &format!(
                "SELECT count(*) FROM chapter_purchase_first_exposures WHERE purchase_id={id}"
            ),
        )
    };
    assert_eq!(exposure(), 0);
    let corrupt = tor_web::with_paid_verified_asset_source(
        fixture.base.clone(),
        Arc::new(ImageWitness {
            source: fixture.source.clone(),
            effect: ImageEffect::Corrupt,
        }),
    );
    denied(
        request(&corrupt, pinned, &token, &body, ACCEPT, IMAGE).await,
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;
    assert_eq!(exposure(), 0);
    exact(
        request(&app, pinned, &token, &body, ACCEPT, IMAGE).await,
        pinned,
    )
    .await;
    assert_eq!(exposure(), 1);
    assert_eq!(
        pg(
            fixture.url,
            &format!(
                "SELECT object_kind FROM chapter_purchase_first_exposures WHERE purchase_id={id}"
            ),
        ),
        "asset"
    );
    // Thirteen successful raster reads in one window must not consume
    // the legacy grant budget (which is still twelve).
    for _ in 0..12 {
        exact(
            request(&app, pinned, &token, &body, ACCEPT, IMAGE).await,
            pinned,
        )
        .await;
    }
    let legacy = request(&app, pinned, &token, &body, "application/json", IMAGE).await;
    assert_eq!(legacy.status(), StatusCode::OK);
    assert_eq!(decode(legacy).await["schema"], "tor.paid_asset_delivery.v1");
    Box::pin(browser::verify(fixture, &token, Some(id))).await;
    let (historical, historical_token) =
        user(&accounts, "drop-u-paid-image-historical@tor-ci.example").await;
    pg(
        fixture.url,
        &format!(
            "INSERT INTO reader_wallet_accounts(user_id,balance_minor,currency)
             VALUES({historical},600,'RUB')"
        ),
    );
    let historical_id = PgCheckout::new(catalog.pool().clone())
        .checkout_once(
            &PurchaseCommand::new(
                PositiveId::new(historical).unwrap(),
                WalletId::new(historical).unwrap(),
                pinned,
                MoneyMinor::new(175).unwrap(),
                IdempotencyKey::parse(&generate_session_token()).unwrap(),
            )
            .unwrap(),
        )
        .await
        .unwrap()
        .purchase_id
        .get();
    let historical_body = json!({"purchase_id": historical_id.to_string()}).to_string();
    for price in [0, 175] {
        fixture.switch_tariff(price).await;
        exact(
            request(
                &app,
                pinned,
                &historical_token,
                &historical_body,
                ACCEPT,
                IMAGE,
            )
            .await,
            pinned,
        )
        .await;
        denied(
            request(&app, pinned, &outsider, &historical_body, ACCEPT, IMAGE).await,
            StatusCode::FORBIDDEN,
        )
        .await;
        Box::pin(browser::verify(
            fixture,
            &historical_token,
            Some(historical_id),
        ))
        .await;
    }
    race(fixture, &token, &body, Revoke::Purchase(id)).await;
    assert_eq!(exposure(), 1);
    println!("DROP_U_TARIFF_PURCHASED_IMAGE_BROWSER_OK");
}

impl Fixture<'_> {
    async fn switch_tariff(&self, price: i64) {
        let catalog = PgCatalog::connect(self.url).await.unwrap();
        let books = PgPaidStorage::new(catalog.pool().clone());
        let before = books
            .inspect_owned_illustrated_tariff_candidate(self.owner, self.book, self.pinned)
            .await
            .unwrap()
            .unwrap();
        let key = generate_session_token();
        let command = ManualTariffChange {
            actor: self.owner,
            book: self.book,
            expected: &before.body,
            new_price: price,
            command_key: &key,
        };
        switch_verified_illustrated_tariff(&books, &self.tariff_source, command, &before)
            .await
            .unwrap();
        let mut expected = before;
        expected.body.price_amount = price;
        expected.body.chapter_revision += 1;
        assert_eq!(
            books
                .inspect_owned_illustrated_tariff_candidate(self.owner, self.book, self.pinned)
                .await
                .unwrap()
                .unwrap(),
            expected
        );
    }
}

async fn layer(fixture: &Fixture<'_>) {
    let catalog = PgCatalog::connect(fixture.url).await.unwrap();
    let accounts = PgAccounts::from_pool(catalog.pool().clone());
    let (buyer, token) = user(&accounts, "drop-u-paid-image-layer@tor-ci.example").await;
    pg(
        fixture.url,
        &format!("INSERT INTO reader_wallet_accounts(user_id,balance_minor,currency) VALUES({buyer},300,'RUB')"),
    );
    let layers = PgLayers::new(catalog.pool().clone());
    let owner = PositiveId::new(fixture.owner).unwrap();
    let layer = PositiveId::new(
        layers
            .create_layer(owner, "Paid image Layer")
            .await
            .unwrap(),
    )
    .unwrap();
    let version = layers
        .add_book(owner, layer, PositiveId::new(fixture.book).unwrap())
        .await
        .unwrap();
    let offer = layers.publish_offer(owner, layer, 90, false).await.unwrap();
    let term = layers
        .buy(&LayerCheckoutCommand {
            actor: PositiveId::new(buyer).unwrap(),
            wallet: WalletId::new(buyer).unwrap(),
            layer,
            offer: PositiveId::new(offer).unwrap(),
            version: PositiveId::new(version).unwrap(),
            expected_price: MoneyMinor::new(90).unwrap(),
            key: IdempotencyKey::parse(&generate_session_token()).unwrap(),
        })
        .await
        .unwrap();
    let app =
        tor_web::with_paid_verified_asset_source(fixture.base.clone(), fixture.source.clone());
    let body = r#"{"source":"layer"}"#;
    exact(
        request(&app, fixture.pinned, &token, body, ACCEPT, IMAGE).await,
        fixture.pinned,
    )
    .await;
    Box::pin(browser::verify(fixture, &token, None)).await;
    race(fixture, &token, body, Revoke::Layer(term.term_id)).await;
    assert_eq!(
        scalar(
            fixture.url,
            &format!("SELECT count(*) FROM chapter_purchase_facts WHERE user_id={buyer}"),
        ),
        0
    );
}

pub(super) async fn verify(
    url: &str,
    owner: i64,
    (registry, store, kek): (&PgStorageRegistry, &S3PrivateStore, &Arc<ContentKek>),
    base: &Router,
) {
    let (book, pinned) = publish(url, owner, (registry, store, kek)).await;
    let catalog = PgCatalog::connect(url).await.unwrap();
    let source = Arc::new(
        PgPrivateDelivery::new(
            catalog.pool().clone(),
            store.clone(),
            kek.clone(),
            STORE.to_owned(),
        )
        .unwrap(),
    );
    let fixture = Fixture {
        url,
        base,
        source: source.clone(),
        text_source: source.clone(),
        tariff_source: PgSelectedChapterSource::new(
            source,
            Arc::new(super::paid_source::FailingRange),
        ),
        pinned,
        owner,
        book,
    };
    direct(&fixture).await;
    layer(&fixture).await;
    Box::pin(superseded::verify(&fixture, store, kek)).await;
    Box::pin(media_scale::verify(&fixture, (registry, store, kek))).await;
    println!("DROP_U_PAID_ASSET_VERIFIED_HTTP_OK");
    println!("DROP_U_PAID_ASSET_VERIFIED_CHROMIUM_OK");
}
