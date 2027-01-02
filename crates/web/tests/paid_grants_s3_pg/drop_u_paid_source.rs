//! Real paid purchase, live Layer and selected encrypted range, not a mock grant.
use super::*;

#[path = "drop_u_paid_source_browser.rs"]
mod browser;
#[cfg(feature = "s3-free")]
#[path = "drop_u_paid_hybrid.rs"]
mod hybrid_transport;

use tor_books::repositories::paid_storage::{ManualTariffChange, TariffCandidate};
use tor_commerce::{
    domain::{
        layers::LayerCheckoutCommand,
        money::{CheckoutRepository, IdempotencyKey, MoneyMinor, PurchaseCommand, WalletId},
    },
    repositories::{checkout::PgCheckout, layers::PgLayers},
};
use tor_contracts::paid_delivery::{ObjectRef, SecretValue};
use tor_storage::{
    repositories::paid_delivery::{PgSelectedChapterSource, PgSelectedSingleDelivery},
    services::encrypted_pack::{EncryptedPackFrame, EncryptedPackFrameStore},
};

pub(super) struct FailingRange;

#[async_trait::async_trait]
impl EncryptedPackFrameStore for FailingRange {
    async fn fetch_encrypted_frame(&self, _: &EncryptedPackFrame) -> Result<Vec<u8>, StorageError> {
        Err(StorageError::Unavailable)
    }
}

// Exercise the real S3 signer, then inject two committed PG placement
// changes before the G guard rechecks its snapshot. The final physical
// placement is SINGLE again; only its generation reveals the ABA race.
struct MovingSigner {
    store: S3PrivateStore,
    catalog: PgEncryptedPackCatalog,
    member: EncryptedPackMember,
    pack: ObjectId,
}

#[async_trait::async_trait]
impl PrivateObjectStore for MovingSigner {
    async fn put_immutable(
        &self,
        object: &ObjectRef,
        ciphertext: &[u8],
    ) -> Result<(), StorageError> {
        self.store.put_immutable(object, ciphertext).await
    }

    async fn head_verified(&self, object: &ObjectRef) -> Result<bool, StorageError> {
        self.store.head_verified(object).await
    }

    async fn get_verified(&self, object: &ObjectRef) -> Result<Vec<u8>, StorageError> {
        self.store.get_verified(object).await
    }

    async fn presign_verified(
        &self,
        object: &ObjectRef,
        ttl: Duration,
    ) -> Result<SecretValue, StorageError> {
        assert_eq!(object, &self.member.object);
        let signed = self.store.presign_verified(object, ttl).await?;
        assert!(
            self.catalog
                .compare_and_select(&self.member, STORE, 4, Some(&self.pack))
                .await?
        );
        assert!(
            self.catalog
                .compare_and_select(&self.member, STORE, 5, None)
                .await?
        );
        Ok(signed)
    }
}

struct RevokingRange {
    packs: S3EncryptedPackStore,
    url: String,
    purchase: i64,
}

#[async_trait::async_trait]
impl EncryptedPackFrameStore for RevokingRange {
    async fn fetch_encrypted_frame(
        &self,
        frame: &EncryptedPackFrame,
    ) -> Result<Vec<u8>, StorageError> {
        let bytes = self.packs.fetch_frame(frame).await?;
        pg(
            &self.url,
            &format!(
                "INSERT INTO chapter_purchase_revocations(purchase_id,reversal_reference,reason)
                 VALUES({},'ci:drop-u-paid-pack-revoke:{}','refund')",
                self.purchase, self.purchase,
            ),
        );
        Ok(bytes)
    }
}

async fn request(app: &Router, chapter: i64, session: &str, csrf: &str, body: &str) -> Response {
    app.clone()
        .oneshot(
            Request::builder()
                .uri(grant_path(chapter))
                .method("POST")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ACCEPT, "text/plain")
                .header(header::ORIGIN, ORIGIN)
                .header("x-csrf-token", csrf)
                .header(
                    header::COOKIE,
                    format!("tor-dev-session={session}; tor-dev-csrf={csrf}"),
                )
                .body(Body::from(body.to_owned()))
                .unwrap(),
        )
        .await
        .unwrap()
}

async fn exact(response: Response, version: PositiveId) {
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/plain; charset=utf-8"
    );
    assert_eq!(
        response.headers()["x-tor-paid-version-id"],
        version.wire().as_str()
    );
    assert_eq!(
        to_bytes(response.into_body(), 200_000)
            .await
            .unwrap()
            .as_ref(),
        "PACK catalog member 2 😀".as_bytes()
    );
}

pub(super) async fn verify(
    url: &str,
    owner: i64,
    book: i64,
    (store, kek, packs): (&S3PrivateStore, &Arc<ContentKek>, &S3EncryptedPackStore),
    member: &EncryptedPackMember,
    pack: &ObjectId,
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let pool = catalog.pool().clone();
    let accounts = PgAccounts::from_pool(pool.clone());
    let (buyer, token) = user(&accounts, "drop-u-paid-pack-buyer@tor-ci.example").await;
    let (historical, historical_token) =
        user(&accounts, "drop-u-paid-pack-historical@tor-ci.example").await;
    let (subscriber, layer_token) = user(&accounts, "drop-u-paid-pack-layer@tor-ci.example").await;
    let (_, outsider) = user(&accounts, "drop-u-paid-pack-outsider@tor-ci.example").await;
    let chapter = member.pinned.chapter_id.get();
    let csrf = generate_session_token();
    pg(
        url,
        &format!(
            "INSERT INTO reader_wallet_accounts(user_id,balance_minor,currency)
                  VALUES({buyer},600,'RUB'),({subscriber},300,'RUB'),({historical},600,'RUB')"
        ),
    );
    let delivery = Arc::new(
        PgPrivateDelivery::new(pool.clone(), store.clone(), kek.clone(), STORE.to_owned()).unwrap(),
    );
    let guarded = tor_web::router_with_postgres_reading_auth_paid_grants_browser(
        catalog.clone(),
        PgReader::new(pool.clone()),
        accounts.clone(),
        false,
        ORIGIN.to_owned(),
        (
            Arc::new(PgSelectedSingleDelivery::new(delivery.clone())),
            ENDPOINT.to_owned(),
        ),
        None,
    )
    .unwrap();
    let moving_delivery = Arc::new(
        PgPrivateDelivery::new(
            pool.clone(),
            MovingSigner {
                store: store.clone(),
                catalog: PgEncryptedPackCatalog::new(pool.clone()),
                member: member.clone(),
                pack: pack.clone(),
            },
            kek.clone(),
            STORE.to_owned(),
        )
        .unwrap(),
    );
    let moving_signer = tor_web::router_with_postgres_reading_auth_paid_grants_browser(
        catalog.clone(),
        PgReader::new(pool.clone()),
        accounts.clone(),
        false,
        ORIGIN.to_owned(),
        (
            Arc::new(PgSelectedSingleDelivery::new(moving_delivery)),
            ENDPOINT.to_owned(),
        ),
        None,
    )
    .unwrap();
    #[cfg(feature = "s3-free")]
    let hybrid = hybrid_transport::router(&catalog, &accounts, &delivery, packs);
    let base = tor_web::router_with_postgres_reading_auth_paid_grants_browser(
        catalog,
        PgReader::new(pool.clone()),
        accounts,
        false,
        ORIGIN.to_owned(),
        (delivery.clone(), ENDPOINT.to_owned()),
        None,
    )
    .unwrap();
    let selected = Arc::new(PgSelectedChapterSource::new(
        delivery.clone(),
        Arc::new(packs.clone()),
    ));
    let app = tor_web::with_paid_verified_source(base.clone(), selected.clone());
    let failing = tor_web::with_paid_verified_source(
        base.clone(),
        Arc::new(PgSelectedChapterSource::new(
            delivery.clone(),
            Arc::new(FailingRange),
        )),
    );
    assert_eq!(
        request(&app, chapter, &token, &csrf, "{}").await.status(),
        StatusCode::FORBIDDEN
    );
    let purchase = PgCheckout::new(pool.clone())
        .checkout_once(
            &PurchaseCommand::new(
                PositiveId::new(buyer).unwrap(),
                WalletId::new(buyer).unwrap(),
                member.pinned,
                MoneyMinor::new(175).unwrap(),
                IdempotencyKey::parse(&generate_session_token()).unwrap(),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(purchase.pinned, member.pinned);
    let purchase_id = purchase.purchase_id.get();
    let body = json!({"purchase_id": purchase_id.to_string()}).to_string();
    let exposure = || {
        scalar(
            url,
            &format!("SELECT count(*) FROM chapter_purchase_first_exposures WHERE purchase_id={purchase_id}"),
        )
    };
    assert_eq!(exposure(), 0);
    let selections = PgEncryptedPackCatalog::new(pool.clone());
    assert!(selections
        .compare_and_select(member, STORE, 0, Some(pack))
        .await
        .unwrap());
    assert_eq!(
        request(&failing, chapter, &token, &csrf, &body)
            .await
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(exposure(), 0);
    let stale = post_grant(&guarded, chapter, Some(&token), Some(&csrf), ORIGIN, &body).await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    assert!(to_bytes(stale.into_body(), 8192).await.unwrap().is_empty());
    assert_eq!(exposure(), 0);
    assert_eq!(
        request(&base, chapter, &token, &csrf, &body).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        request(&app, chapter, &outsider, &csrf, &body)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    exact(
        request(&app, chapter, &token, &csrf, &body).await,
        member.pinned.version_id,
    )
    .await;
    assert_eq!(exposure(), 1);
    #[cfg(feature = "s3-free")]
    hybrid_transport::verify(&hybrid, member, (purchase_id, &token, &csrf), false).await;
    // Existing JSON clients keep the signed SINGLE compatibility transport.
    let legacy = post_grant(&app, chapter, Some(&token), Some(&csrf), ORIGIN, &body).await;
    assert_eq!(legacy.status(), StatusCode::OK);
    assert_eq!(decode(legacy).await["schema"], "tor.paid_delivery.v1");

    let layers = PgLayers::new(pool.clone());
    let actor = PositiveId::new(owner).unwrap();
    let layer = PositiveId::new(
        layers
            .create_layer(actor, "PACK paid source")
            .await
            .unwrap(),
    )
    .unwrap();
    let version = layers
        .add_book(actor, layer, PositiveId::new(book).unwrap())
        .await
        .unwrap();
    let offer = layers.publish_offer(actor, layer, 90, false).await.unwrap();
    let purchased = layers
        .buy(&LayerCheckoutCommand {
            actor: PositiveId::new(subscriber).unwrap(),
            wallet: WalletId::new(subscriber).unwrap(),
            layer,
            offer: PositiveId::new(offer).unwrap(),
            version: PositiveId::new(version).unwrap(),
            expected_price: MoneyMinor::new(90).unwrap(),
            key: IdempotencyKey::parse(&generate_session_token()).unwrap(),
        })
        .await
        .unwrap();
    exact(
        request(&app, chapter, &layer_token, &csrf, r#"{"source":"layer"}"#).await,
        member.pinned.version_id,
    )
    .await;
    assert_eq!(
        scalar(
            url,
            &format!("SELECT count(*) FROM chapter_purchase_facts WHERE user_id={subscriber}")
        ),
        0
    );
    browser::verify(
        &app,
        Some(&failing),
        member.pinned,
        (purchase_id, &token),
        Some(&layer_token),
    )
    .await;
    pg(
        url,
        &format!(
            "INSERT INTO commerce_layer_term_revocations(term_id,reason,reversal_reference)
                  VALUES({},'legal_block','ci:drop-u-paid-layer-revoke:{}')",
            purchased.term_id, purchased.term_id
        ),
    );
    assert_eq!(
        request(&app, chapter, &layer_token, &csrf, r#"{"source":"layer"}"#)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );

    let books = PgPaidStorage::new(pool.clone());
    let paid = books
        .inspect_owned_tariff_candidate(owner, book, member.pinned)
        .await
        .unwrap()
        .unwrap();
    // Keep the original rate-limit/race witness independent of the extra
    // browser reads; both purchases are genuine and pinned to the same edition.
    let historical_id = PgCheckout::new(pool.clone())
        .checkout_once(
            &PurchaseCommand::new(
                PositiveId::new(historical).unwrap(),
                WalletId::new(historical).unwrap(),
                member.pinned,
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
    let opened = switch_tariff(&books, &selected, owner, book, &paid, 0).await;
    exact(
        request(&app, chapter, &historical_token, &csrf, &historical_body).await,
        member.pinned.version_id,
    )
    .await;
    assert_eq!(
        request(&app, chapter, &outsider, &csrf, &historical_body)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    browser::verify(
        &app,
        Some(&failing),
        member.pinned,
        (historical_id, &historical_token),
        None,
    )
    .await;
    switch_tariff(&books, &selected, owner, book, &opened, 175).await;
    exact(
        request(&app, chapter, &historical_token, &csrf, &historical_body).await,
        member.pinned.version_id,
    )
    .await;
    assert_eq!(
        request(&app, chapter, &outsider, &csrf, &historical_body)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert!(selections
        .compare_and_select(member, STORE, 1, None)
        .await
        .unwrap());
    let direct = post_grant(&guarded, chapter, Some(&token), Some(&csrf), ORIGIN, &body).await;
    assert_eq!(direct.status(), StatusCode::OK);
    let direct = decode(direct).await;
    assert_eq!(direct["version_id"], member.pinned.version_id.wire());
    assert_eq!(direct["schema"], "tor.paid_delivery.v1");
    assert_eq!(
        post_grant(
            &guarded,
            chapter,
            Some(&outsider),
            Some(&csrf),
            ORIGIN,
            &body
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    #[cfg(feature = "s3-free")]
    {
        hybrid_transport::verify(&hybrid, member, (purchase_id, &token, &csrf), true).await;
        browser::verify_direct(&hybrid, member.pinned, (historical_id, &historical_token)).await;
    }
    // Preserve the original buyer's explicit SINGLE check, too.
    exact(
        request(&app, chapter, &token, &csrf, &body).await,
        member.pinned.version_id,
    )
    .await;
    assert_eq!(exposure(), 1);
    browser::verify(
        &app,
        None,
        member.pinned,
        (historical_id, &historical_token),
        None,
    )
    .await;
    assert!(selections
        .compare_and_select(member, STORE, 2, Some(pack))
        .await
        .unwrap());
    let race = tor_web::with_paid_verified_source(
        base,
        Arc::new(PgSelectedChapterSource::new(
            delivery,
            Arc::new(RevokingRange {
                packs: packs.clone(),
                url: url.to_owned(),
                purchase: purchase_id,
            }),
        )),
    );
    let denied = request(&race, chapter, &token, &csrf, &body).await;
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    assert!(to_bytes(denied.into_body(), 8192).await.unwrap().is_empty());
    assert_eq!(exposure(), 1);
    assert!(selections
        .compare_and_select(member, STORE, 3, None)
        .await
        .unwrap());
    let raced = post_grant(
        &moving_signer,
        chapter,
        Some(&historical_token),
        Some(&csrf),
        ORIGIN,
        &historical_body,
    )
    .await;
    assert_eq!(raced.status(), StatusCode::CONFLICT);
    assert!(to_bytes(raced.into_body(), 8192).await.unwrap().is_empty());
    let restored = selections.selection(member, STORE).await.unwrap();
    assert_eq!(restored.generation, 6);
    assert!(restored.pack.is_none());
    let direct = post_grant(
        &guarded,
        chapter,
        Some(&historical_token),
        Some(&csrf),
        ORIGIN,
        &historical_body,
    )
    .await;
    assert_eq!(direct.status(), StatusCode::OK);
    assert_eq!(
        decode(direct).await["version_id"],
        member.pinned.version_id.wire()
    );
    assert_eq!(
        post_grant(&guarded, chapter, Some(&token), Some(&csrf), ORIGIN, &body)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    println!("DIRECT_SELECTED_SINGLE_GENERATION_FENCE_OK");
    println!("DROP_U_PAID_SELECTED_SOURCE_HTTP_OK");
    println!("DROP_U_TARIFF_PURCHASED_TEXT_BROWSER_OK");
}

async fn switch_tariff(
    books: &PgPaidStorage,
    source: &PgSelectedChapterSource<S3PrivateStore>,
    owner: i64,
    book: i64,
    expected: &TariffCandidate,
    price: i64,
) -> TariffCandidate {
    let key = generate_session_token();
    tor_web::paid_author_publish::switch_verified_manual_tariff(
        books,
        source,
        ManualTariffChange {
            actor: owner,
            book,
            expected,
            new_price: price,
            command_key: &key,
        },
    )
    .await
    .unwrap();
    let mut next = expected.clone();
    next.price_amount = price;
    next.chapter_revision += 1;
    let actual = books
        .inspect_owned_tariff_candidate(owner, book, expected.pinned)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(actual, next);
    actual
}
