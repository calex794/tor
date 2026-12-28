//! Real PG/MinIO + private HTTP/Chromium Layer archive, selected PACK.
use super::*;
use std::sync::Arc;
use tor_books::{
    repositories::paid_storage::PgPaidStorage,
    services::authoring::{save_chapter, SaveChapterRequest},
};
use tor_contracts::paid_delivery::{ChapterVersionPort, ChapterVersionRef, ObjectId};
use tor_storage::{
    domain::provider::StorageError,
    repositories::{
        encrypted_pack_catalog::PgEncryptedPackCatalog,
        encrypted_pack_s3::S3EncryptedPackStore,
        paid_delivery::{PgPrivateDelivery, PgSelectedChapterSource},
        s3::S3PrivateStore,
    },
    services::{
        crypto::{ContentKek, ContentKeyring},
        encrypted_pack::{
            prepare_encrypted_pack, EncryptedPackFrame, EncryptedPackFrameStore,
            EncryptedPackMember,
        },
        provider::PrivateObjectStore,
    },
};
use tor_web::PgPaidAuthorPublisher;

#[path = "encrypted_source/illustrated.rs"]
mod illustrated;

const STORE: &str = "tor-drop-u-layer-cipher-ci";
const FROZEN: &str = "Frozen encrypted FREE V1 <script>globalThis.__layerFreeXss=1</script>";

struct RevokingRange {
    packs: S3EncryptedPackStore,
    url: String,
    term: i64,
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
                "INSERT INTO commerce_layer_term_revocations(term_id,reason,reversal_reference)
                 VALUES({},'legal_block','ci:drop-u-layer-revoke:{}')",
                self.term, self.term,
            ),
        );
        Ok(bytes)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "disposable PG18 tor_ci, loopback MinIO and Chromium only"]
async fn drop_u_layer_archive_reads_selected_encrypted_pack() {
    if !isolated_env::child_ready(
        "encrypted_source::drop_u_layer_archive_reads_selected_encrypted_pack",
        &["TOR_LAYER_FREE_ARCHIVE_ENABLED"],
    ) {
        return;
    }
    let url = env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("@127.0.0.1:5432/tor_ci"));
    assert_eq!(env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(env::var("TOR_TEST_S3_ENDPOINT").as_deref(), Ok(ENDPOINT));
    let client = Client::from_conf(
        aws_sdk_s3::Config::builder()
            .behavior_version(BehaviorVersion::latest())
            .region(Region::new("us-east-1"))
            .credentials_provider(Credentials::new(
                env::var("TOR_TEST_S3_ACCESS_KEY").unwrap(),
                env::var("TOR_TEST_S3_SECRET_KEY").unwrap(),
                None,
                None,
                "drop-u-layer-cipher-ci",
            ))
            .endpoint_url(ENDPOINT)
            .force_path_style(true)
            .retry_config(RetryConfig::standard().with_max_attempts(1))
            .build(),
    );
    client.create_bucket().bucket(STORE).send().await.unwrap();
    let store = S3PrivateStore::new(client.clone(), STORE.to_owned()).unwrap();
    let packs = S3EncryptedPackStore::new(client.clone());
    let free_store = S3FreeChapterStore::new(client, STORE.to_owned()).unwrap();
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool().clone();
    let accounts = PgAccounts::from_pool(pool.clone());
    let (owner, owner_session, owner_hash) = user(&accounts, "cipher-owner").await;
    let (buyer, token, _) = user(&accounts, "cipher-buyer").await;
    let (image_buyer, image_token, _) = user(&accounts, "image-race-buyer").await;
    let (_, outsider, _) = user(&accounts, "cipher-outsider").await;
    let (moderator, moderator_session, _) = user(&accounts, "cipher-moderator").await;
    pg(
        &url,
        &format!("INSERT INTO account_roles(user_id,role,is_active) VALUES({moderator},'moderator',true)"),
    );
    let book: i64 = pg(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:drop-u-layer-cipher','ru','Layer cipher','public',{owner},'basic') RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let kek = Arc::new(ContentKek::from_bytes([0x74; 32]));
    let publisher = PgPaidAuthorPublisher::new(
        catalog,
        store.clone(),
        Arc::new(ContentKeyring::v1_only(kek.clone())),
        STORE.to_owned(),
    )
    .unwrap();
    let books = PgPaidStorage::new(pool.clone());
    let mut sources = Vec::new();
    for (number, body) in [(1, FROZEN), (2, "Unrelated PAID neighbor")] {
        let entry = save_chapter(SaveChapterRequest {
            book_id: u64::try_from(book).expect("nonnegative fixture book ID"),
            chapter_id: None,
            number,
            expected_revision: 0,
            title: "Layer cipher fixture",
            body,
            access: "paid",
            price_amount: 175,
            command_key: &generate_session_token(),
        })
        .unwrap();
        publisher.publish_bodyless(owner, &entry).await.unwrap();
        let chapter: i64 = pg(
            &url,
            &format!("SELECT id FROM chapters WHERE book_id={book} AND chapter_no={number}"),
        )
        .parse()
        .unwrap();
        let version: i64 = pg(
            &url,
            &format!("SELECT version_id FROM chapter_publications WHERE chapter_id={chapter}"),
        )
        .parse()
        .unwrap();
        let pinned = ChapterVersionRef {
            chapter_id: id(chapter),
            version_id: id(version),
        };
        let encrypted = books.encrypted_chapter(pinned).await.unwrap().unwrap();
        let bytes = store.get_verified(&encrypted.object).await.unwrap();
        sources.push((
            EncryptedPackMember {
                pinned,
                object: encrypted.object,
            },
            bytes,
        ));
    }
    let illustrated = illustrated::prepare(&url, &store, &kek, owner, book).await;
    let member = &sources[0].0;
    let chapter = member.pinned.chapter_id.get();
    let version = member.pinned.version_id.get();
    // Only this disposable fixture simulates the not-yet-enabled tariff switch.
    pg(
        &url,
        &format!("UPDATE chapters SET access_level='free',price_amount=0,edit_revision=edit_revision+1 WHERE id={chapter}"),
    );
    let pack_id = ObjectId::parse("a18bf0c4-2026-4050-8354-00000000c001").unwrap();
    let prepared = prepare_encrypted_pack(STORE, &pack_id, &sources).unwrap();
    let proof = packs.upload_and_verify(&prepared).await.unwrap();
    let placements = PgEncryptedPackCatalog::new(pool.clone());
    placements.record_candidate(&proof).await.unwrap();

    let layers = PgLayers::new(pool.clone());
    let layer = layers
        .create_layer(id(owner), "Encrypted archive")
        .await
        .unwrap();
    let term_version = layers
        .add_book(id(owner), id(layer), id(book))
        .await
        .unwrap();
    let offer = layers
        .publish_offer(id(owner), id(layer), 90, true)
        .await
        .unwrap();
    pg(
        &url,
        &format!("INSERT INTO reader_wallet_accounts(user_id,balance_minor,currency) VALUES({buyer},300,'RUB')"),
    );
    let purchased = layers
        .buy(&LayerCheckoutCommand {
            actor: id(buyer),
            wallet: WalletId::new(buyer).unwrap(),
            layer: id(layer),
            offer: id(offer),
            version: id(term_version),
            expected_price: MoneyMinor::new(90).unwrap(),
            key: IdempotencyKey::parse(&generate_session_token()).unwrap(),
        })
        .await
        .unwrap();
    // Independent paid origin: the image and text race tests must not
    // revoke the same term and thereby skip the second real storage read.
    pg(
        &url,
        &format!("INSERT INTO reader_wallet_accounts(user_id,balance_minor,currency) VALUES({image_buyer},300,'RUB')"),
    );
    let image_purchase = layers
        .buy(&LayerCheckoutCommand {
            actor: id(image_buyer),
            wallet: WalletId::new(image_buyer).unwrap(),
            layer: id(layer),
            offer: id(offer),
            version: id(term_version),
            expected_price: MoneyMinor::new(90).unwrap(),
            key: IdempotencyKey::parse(&generate_session_token()).unwrap(),
        })
        .await
        .unwrap();
    let author = PgAuthoring::new(pool.clone());
    let revision = author
        .ordinary_deletion_view(owner, book)
        .await
        .unwrap()
        .unwrap()
        .revision;
    let pending = author
        .advance_ordinary_deletion(
            owner,
            book,
            revision,
            "start",
            &session_token_digest(&owner_session),
            &owner_hash,
        )
        .await
        .unwrap();
    accounts
        .moderate_ordinary_deletion(
            &session_token_digest(&moderator_session),
            book,
            pending,
            "approve",
            "",
        )
        .await
        .unwrap();

    isolated_env::assert_enabled(&["TOR_LAYER_FREE_ARCHIVE_ENABLED"]);
    let base = tor_web::free_reader_http::router(
        accounts.clone(),
        false,
        ORIGIN.to_owned(),
        free_store,
        STORE.to_owned(),
        ENDPOINT.to_owned(),
    )
    .unwrap();
    let delivery = Arc::new(PgPrivateDelivery::new(pool, store, kek, STORE.to_owned()).unwrap());
    let image_app = tor_web::free_reader_http::with_encrypted_layer_asset_source(
        base.clone(),
        delivery.clone(),
    );
    let app = tor_web::free_reader_http::with_encrypted_layer_source(
        base.clone(),
        Arc::new(PgSelectedChapterSource::new(
            delivery.clone(),
            Arc::new(packs.clone()),
        )),
    );
    let path = format!("/api/v1/reader/layer/free/{chapter}/grant");
    let csrf = generate_session_token();
    illustrated::verify(&base, &image_app, illustrated, &token, &outsider, &csrf).await;
    async fn request(
        app: &Router,
        path: &str,
        csrf: &str,
        session: Option<&str>,
        origin: Option<&str>,
    ) -> Response {
        call(app, Method::POST, path, session, Some(csrf), origin).await
    }
    async fn exact(response: Response, version: i64) {
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "text/plain; charset=utf-8"
        );
        assert_eq!(
            response.headers()["x-tor-free-version-id"],
            version.to_string().as_str()
        );
        assert_eq!(
            to_bytes(response.into_body(), 200_000)
                .await
                .unwrap()
                .as_ref(),
            FROZEN.as_bytes()
        );
    }
    exact(
        request(&app, &path, &csrf, Some(&token), Some(ORIGIN)).await,
        version,
    )
    .await;
    assert!(placements
        .compare_and_select(member, STORE, 0, Some(&pack_id))
        .await
        .unwrap());
    exact(
        request(&app, &path, &csrf, Some(&token), Some(ORIGIN)).await,
        version,
    )
    .await;
    assert_eq!(
        request(&app, &path, &csrf, Some(&outsider), Some(ORIGIN))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        request(&app, &path, &csrf, Some(&token), None)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    live_chromium::verify(&app, chapter, version, &token, &outsider, (FROZEN, true)).await;

    let illustrated_app =
        tor_web::free_reader_http::with_encrypted_layer_asset_source(app.clone(), delivery.clone());
    let illustrated_path = format!(
        "/api/v1/reader/layer/free/{}/grant",
        illustrated.chapter_id.get()
    );
    // An old browser without negotiated image support must not receive the
    // illustrated body even when both server extensions are assembled.
    assert_eq!(
        request(
            &illustrated_app,
            &illustrated_path,
            &csrf,
            Some(&token),
            Some(ORIGIN)
        )
        .await
        .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    live_chromium::verify_with_asset(
        &illustrated_app,
        illustrated.chapter_id.get(),
        illustrated.version_id.get(),
        &token,
        &outsider,
        (illustrated::MARKDOWN, true, Some(illustrated::ASSET)),
    )
    .await;

    illustrated::verify_inflight_revocation(
        &base,
        delivery.clone(),
        illustrated,
        &image_token,
        &csrf,
        (&url, image_purchase.term_id),
    )
    .await;

    // Real Range succeeds, then D's actual historical term is revoked before
    // plaintext may leave the handler. No fallback or new entitlement.
    let race = tor_web::free_reader_http::with_encrypted_layer_source(
        base,
        Arc::new(PgSelectedChapterSource::new(
            delivery,
            Arc::new(RevokingRange {
                packs,
                url: url.clone(),
                term: purchased.term_id,
            }),
        )),
    );
    let denied = request(&race, &path, &csrf, Some(&token), Some(ORIGIN)).await;
    assert_eq!(denied.status(), StatusCode::NOT_FOUND);
    assert!(to_bytes(denied.into_body(), 8192).await.unwrap().is_empty());
    assert_eq!(
        request(&app, &path, &csrf, Some(&token), Some(ORIGIN))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    illustrated::assert_revoked(&image_app, illustrated, &token, &csrf).await;
    println!("DROP_U_LAYER_ARCHIVE_SELECTED_SOURCE_OK");
    println!("DROP_U_LAYER_ARCHIVE_ASSET_HTTP_OK");
    println!("DROP_U_LAYER_ARCHIVE_ASSET_CHROMIUM_OK");
    println!("DROP_U_LAYER_ARCHIVE_ASSET_INFLIGHT_REVOKE_OK");
}
