//! Real archived Layer image bytes and revocation after verified MinIO I/O.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use tor_books::repositories::{paid_assets::PgPaidAssets, paid_storage::PaidPublication};
use tor_contracts::paid_delivery::{
    DeliveryError, EncryptedObjectRef, VerifiedAssetSource, VerifiedAssetSourcePort,
};
use tor_storage::{
    repositories::registry::PgStorageRegistry,
    services::{
        crypto::{seal_asset, seal_chapter},
        provider::upload_and_verify,
    },
};

pub(super) const ASSET: &str = "a18bf0c4-2026-4050-8354-00000000c003";
const BODY: &str = "a18bf0c4-2026-4050-8354-00000000c002";
pub(super) const MARKDOWN: &str = concat!(
    "Archive image\n\n![Image](asset:a18bf0c4-2026-4050-8354-00000000c003)\n\n",
    "![Repeat](asset:a18bf0c4-2026-4050-8354-00000000c003)\n\n",
    "![External](https://evil.invalid/image.png)\n\n",
    "<script>globalThis.__layerFreeXss=1</script>"
);
const PNG: &str = concat!(
    "89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c4890000000d49444154",
    "789c63f8cfc0f01f00050001ff89993d1d0000000049454e44ae426082"
);

pub(super) async fn prepare(
    url: &str,
    store: &S3PrivateStore,
    kek: &Arc<ContentKek>,
    owner: i64,
    book: i64,
) -> ChapterVersionRef {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let pool = catalog.pool();
    let books = PgPaidStorage::new(pool.clone());
    let registry = PgStorageRegistry::new(pool.clone());
    let entry = save_chapter(SaveChapterRequest {
        book_id: u64::try_from(book).expect("nonnegative fixture book ID"),
        chapter_id: None,
        number: 3,
        expected_revision: 0,
        title: "Illustrated frozen edition",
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
        chapter_id: id(prepared.chapter_id),
        version_id: id(prepared.version_id),
    };
    let body = ObjectId::parse(BODY).unwrap();
    let sealed = seal_chapter(pinned, body.clone(), MARKDOWN, kek).unwrap();
    let body_object = registry.reserve_pending(&sealed, kek, STORE).await.unwrap();
    let receipt = upload_and_verify(store, &body_object, &sealed.ciphertext)
        .await
        .unwrap();
    registry.mark_ready(&receipt).await.unwrap();
    let asset = ObjectId::parse(ASSET).unwrap();
    let image = seal_asset(
        pinned,
        asset.clone(),
        &hex::decode(PNG).unwrap(),
        "image/png",
        kek,
    )
    .unwrap();
    let ring = ContentKeyring::v1_only(kek.clone());
    let object = registry
        .reserve_pending_asset(&image, &ring, STORE)
        .await
        .unwrap();
    let receipt = upload_and_verify(store, &object, &image.ciphertext)
        .await
        .unwrap();
    registry.mark_ready(&receipt).await.unwrap();
    PgPaidAssets::new(pool.clone())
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
    pg(
        url,
        &format!(
            "UPDATE chapters SET access_level='free',price_amount=0,edit_revision=edit_revision+1 WHERE id={}",
            pinned.chapter_id.get()
        ),
    );
    pinned
}

fn path(pinned: ChapterVersionRef, version: i64, asset: &str) -> String {
    format!(
        "/api/v1/reader/layer/free/{}/assets/{version}/{asset}",
        pinned.chapter_id.get()
    )
}

async fn request(app: &Router, path: &str, session: &str, csrf: &str) -> Response {
    call(
        app,
        Method::POST,
        path,
        Some(session),
        Some(csrf),
        Some(ORIGIN),
    )
    .await
}

pub(super) async fn verify(
    base: &Router,
    app: &Router,
    pinned: ChapterVersionRef,
    buyer: &str,
    outsider: &str,
    csrf: &str,
) {
    let version = pinned.version_id.get();
    let asset_path = path(pinned, version, ASSET);
    assert_eq!(
        request(base, &asset_path, buyer, csrf).await.status(),
        StatusCode::NOT_FOUND
    );
    let response = request(app, &asset_path, buyer, csrf).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        response.headers()["cross-origin-resource-policy"],
        "same-origin"
    );
    assert!(!response.headers().contains_key(header::LOCATION));
    assert_eq!(
        to_bytes(response.into_body(), 8 * 1024 * 1024)
            .await
            .unwrap()
            .as_ref(),
        hex::decode(PNG).unwrap().as_slice()
    );
    for invalid in [
        path(pinned, version + 1, ASSET),
        path(pinned, version, BODY),
    ] {
        assert_eq!(
            request(app, &invalid, buyer, csrf).await.status(),
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(
        request(app, &asset_path, outsider, csrf).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            app,
            Method::POST,
            &asset_path,
            Some(buyer),
            Some(csrf),
            None
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
}

pub(super) async fn assert_revoked(
    app: &Router,
    pinned: ChapterVersionRef,
    buyer: &str,
    csrf: &str,
) {
    let response = request(
        app,
        &path(pinned, pinned.version_id.get(), ASSET),
        buyer,
        csrf,
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert!(to_bytes(response.into_body(), 8192)
        .await
        .unwrap()
        .is_empty());
}

// Read the genuine registered raster first, then revoke the real D term
// before returning to C. A denial alone cannot satisfy this witness.
struct RevokingImage {
    source: Arc<dyn VerifiedAssetSourcePort>,
    url: String,
    term: i64,
    fired: AtomicBool,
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
        assert_eq!(image.media_type, "image/png");
        assert_eq!(image.bytes, hex::decode(PNG).unwrap());
        pg(
            &self.url,
            &format!(
                "INSERT INTO commerce_layer_term_revocations(term_id,reason,reversal_reference)
                 VALUES({},'legal_block','ci:drop-u-layer-image-race:{}')",
                self.term, self.term
            ),
        );
        self.fired.store(true, Ordering::SeqCst);
        Ok(image)
    }
}

pub(super) async fn verify_inflight_revocation(
    base: &Router,
    source: Arc<dyn VerifiedAssetSourcePort>,
    pinned: ChapterVersionRef,
    buyer: &str,
    csrf: &str,
    (url, term): (&str, i64),
) {
    let source = Arc::new(RevokingImage {
        source,
        url: url.to_owned(),
        term,
        fired: AtomicBool::new(false),
    });
    let race =
        tor_web::free_reader_http::with_encrypted_layer_asset_source(base.clone(), source.clone());
    assert_revoked(&race, pinned, buyer, csrf).await;
    assert!(
        source.fired.load(Ordering::SeqCst),
        "must revoke after real verified image I/O, not before authorization"
    );
    // A second request is denied without repeating storage I/O.
    assert_revoked(&race, pinned, buyer, csrf).await;
}
