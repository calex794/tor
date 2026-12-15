//! Real PG/MinIO proof for exact current/saved FREE encrypted image rights.
//! Real opt-in image HTTP and reader fixture; no production activation.
use super::*;
use tor_contracts::paid_delivery::{
    ChapterAssetPort, ChapterVersionPort, DeliveryError, EncryptedObjectRef, FreeEditionAssetPort,
    PrivateObjectDeliveryPort, VerifiedAssetSource, VerifiedAssetSourcePort,
};
use tor_reading::{
    repositories::{free_open_capture::PgFreeOpenCapture, free_s3_ref::PgFreeS3Ref, PgLibrary},
    services::paid_delivery::{
        issue_free_edition_asset_grant, read_current_encrypted_free_asset_body,
        read_free_edition_asset_source, read_saved_encrypted_free_asset_body, AssetBearingFreePort,
        CurrentEncryptedFreePort, FreeAssetAccess,
    },
};

#[path = "drop_u_asset_browser.rs"]
mod browser;
#[path = "drop_u_tariff_illustrated_pack.rs"]
mod illustrated_pack;
#[path = "drop_u_pack_catalog.rs"]
mod pack_catalog;
#[path = "drop_u_tariff_illustrated.rs"]
mod tariff_illustrated;

// Separate UUID range from opening checkout-race and cap fixtures.
const ASSET: &str = "a18bf0c4-2026-4050-8354-00000000a003";
const BODY: &str = "a18bf0c4-2026-4050-8354-00000000a001";
const TEXT: &str = "DROP-U image witness\n\n![Image](asset:a18bf0c4-2026-4050-8354-00000000a003)";

enum ImageEffect {
    Corrupt,
    Revoke { url: String, actor: i64 },
}

struct ImageWitness {
    source: Arc<dyn VerifiedAssetSourcePort>,
    effect: ImageEffect,
}

#[async_trait::async_trait]
impl VerifiedAssetSourcePort for ImageWitness {
    async fn read_verified_free_edition_asset(
        &self,
        pinned: ChapterVersionRef,
        body: &ObjectId,
        encrypted: &EncryptedObjectRef,
    ) -> Result<VerifiedAssetSource, DeliveryError> {
        let mut image = self
            .source
            .read_verified_free_edition_asset(pinned, body, encrypted)
            .await?;
        match &self.effect {
            ImageEffect::Corrupt => *image.bytes.last_mut().unwrap() ^= 1,
            ImageEffect::Revoke { url, actor } => {
                pg(
                    url,
                    &format!("UPDATE sessions SET revoked_at=now() WHERE user_id={actor}"),
                );
            }
        }
        Ok(image)
    }
}

pub(super) async fn verify(
    url: &str,
    (owner, session): (i64, &str),
    (registry, store, kek): (&PgStorageRegistry, &S3PrivateStore, &Arc<ContentKek>),
    base_app: &Router,
) {
    pack_catalog::verify(url, (owner, session), (registry, store, kek), base_app).await;
    let catalog = PgCatalog::connect(url).await.unwrap();
    let pool = catalog.pool().clone();
    let accounts = PgAccounts::from_pool(pool.clone());
    let library = PgLibrary::new(pool.clone());
    let capture = PgFreeOpenCapture::new(pool.clone());
    let books = PgPaidStorage::new(pool.clone());
    let assets = PgPaidAssets::new(pool.clone());
    let authority = PgFreeS3Ref::new(pool.clone());
    let signer =
        PgPrivateDelivery::new(pool, store.clone(), kek.clone(), STORE.to_owned()).unwrap();
    let (reader, token) = user(&accounts, "drop-u-image-reader@tor-ci.example").await;
    let (other, other_token) = user(&accounts, "drop-u-image-other@tor-ci.example").await;
    let digest = session_token_digest(&token);
    let foreign = session_token_digest(&other_token);
    let book = scalar(
        url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:drop-u-assets','ru','DROP-U assets','public',{owner},'basic') RETURNING id"
        ),
    );
    // Exercise the real bodyless reservation and publication contract.
    // The historical helper deliberately stores PG plaintext and is not
    // eligible for DROP-U's encrypted-only current/saved rights.
    let entry = tor_books::services::authoring::save_chapter(
        tor_books::services::authoring::SaveChapterRequest {
            book_id: book as u64,
            chapter_id: None,
            number: 1,
            expected_revision: 0,
            title: "Exact image",
            body: TEXT,
            access: "paid",
            price_amount: 175,
            command_key: &generate_session_token(),
        },
    )
    .unwrap();
    let prepared = books
        .prepare_new_paid_chapter_bodyless(owner, &entry)
        .await
        .unwrap();
    let chapter = prepared.chapter_id;
    let pinned = ChapterVersionRef {
        chapter_id: PositiveId::new(chapter).unwrap(),
        version_id: PositiveId::new(prepared.version_id).unwrap(),
    };
    let body = ObjectId::parse(BODY).unwrap();
    let sealed = seal_chapter(pinned, body.clone(), TEXT, kek).unwrap();
    let body_object = registry.reserve_pending(&sealed, kek, STORE).await.unwrap();
    let body_receipt = upload_and_verify(store, &body_object, &sealed.ciphertext)
        .await
        .unwrap();
    registry.mark_ready(&body_receipt).await.unwrap();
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
    assets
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
            TEXT,
        )
        .await
        .unwrap();
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT body_markdown IS NULL FROM chapter_versions WHERE id={}",
                pinned.version_id.get()
            ),
        ),
        "t"
    );
    assert!(books
        .inspect_owned_tariff_candidate(owner, book, pinned)
        .await
        .unwrap()
        .is_none());
    tariff_illustrated::verify(url, owner, book, pinned, store, kek, 175).await;
    let before = books.encrypted_chapter(pinned).await.unwrap().unwrap();
    let image_before = assets
        .encrypted_asset(pinned, &asset)
        .await
        .unwrap()
        .unwrap();
    let issue = |access| {
        issue_free_edition_asset_grant(&authority, &assets, &signer, pinned, &asset, access)
    };
    assert_eq!(
        issue(FreeAssetAccess::Current(None)).await.unwrap_err(),
        DeliveryError::Hidden
    );
    pg(
        url,
        &format!(
            "UPDATE chapters SET access_level='free',price_amount=0,edit_revision=edit_revision+1
             WHERE id={chapter}"
        ),
    );
    assert!(authority
        .current_encrypted_free(pinned.chapter_id, None)
        .await
        .unwrap()
        .is_none());
    assert!(books
        .inspect_owned_tariff_candidate(owner, book, pinned)
        .await
        .unwrap()
        .is_none());
    tariff_illustrated::verify(url, owner, book, pinned, store, kek, 0).await;
    println!("DROP_U_TARIFF_ILLUSTRATED_PREFLIGHT_OK");
    println!("DROP_U_TARIFF_ILLUSTRATED_DENIAL_OK");
    assert!(signer
        .grant_verified_object(&image_before, std::time::Duration::from_secs(90))
        .await
        .is_err());
    tariff_illustrated::verify_switches(url, owner, book, pinned, store, kek).await;
    tariff_illustrated::verify_scheduled(url, (owner, session), book, pinned, (store, kek)).await;
    let current = authority
        .current_with_assets(pinned.chapter_id, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(current.encrypted, before);
    let current_body =
        |digest| read_current_encrypted_free_asset_body(&authority, &signer, pinned, digest);
    let saved_body =
        |digest| read_saved_encrypted_free_asset_body(&authority, &signer, pinned, digest);
    assert_eq!(current_body(None).await.unwrap().as_deref(), Some(TEXT));
    let wrong = ChapterVersionRef {
        version_id: PositiveId::new(pinned.version_id.get().checked_add(1).unwrap()).unwrap(),
        ..pinned
    };
    assert!(matches!(
        read_current_encrypted_free_asset_body(&authority, &signer, wrong, None).await,
        Err(DeliveryError::Conflict)
    ));
    assert_eq!(
        assets
            .encrypted_free_edition_asset(pinned, &body, &asset)
            .await
            .unwrap()
            .unwrap(),
        image_before
    );
    assert!(assets
        .encrypted_free_edition_asset(pinned, &asset, &asset)
        .await
        .unwrap()
        .is_none());
    assert!(signer
        .grant_verified_free_edition_asset(
            pinned,
            &asset,
            &image_before,
            std::time::Duration::from_secs(90)
        )
        .await
        .is_err());
    let read = |access| {
        read_free_edition_asset_source(&authority, &assets, &signer, pinned, &asset, access)
    };
    let expected_png = hex::decode(PNG).unwrap();
    let image_source = Arc::new(
        PgPrivateDelivery::new(catalog.pool(), store.clone(), kek.clone(), STORE.to_owned())
            .unwrap(),
    );
    let http = tor_web::free_reader_http::with_encrypted_single_reader_and_assets(
        base_app.clone(),
        accounts.clone(),
        false,
        ORIGIN.to_owned(),
        image_source.clone(),
        ENDPOINT.to_owned(),
        (image_source.clone(), image_source.clone()),
    )
    .unwrap();
    let (_, browser_token) = user(&accounts, "drop-u-image-browser@tor-ci.example").await;
    let path = format!(
        "/api/v1/chapters/{chapter}/free-assets/{ASSET}?version_id={}",
        pinned.version_id.get()
    );
    assert_image(http_get(&http, &path, None, false).await, &expected_png).await;
    browser::verify(&http, pinned, &browser_token, "open").await;
    let open = read(FreeAssetAccess::Current(None)).await.unwrap();
    assert_eq!(open.media_type, "image/png");
    assert_eq!(open.bytes, expected_png);
    let corrupted = ImageWitness {
        source: image_source.clone(),
        effect: ImageEffect::Corrupt,
    };
    assert!(matches!(
        read_free_edition_asset_source(
            &authority,
            &assets,
            &corrupted,
            pinned,
            &asset,
            FreeAssetAccess::Current(None),
        )
        .await,
        Err(DeliveryError::Unavailable)
    ));
    assert!(signer
        .read_verified_free_edition_asset(pinned, &asset, &image_before)
        .await
        .is_err());

    // The existing guarded one-book CI fixture never changes production DDL.
    super::drop_u_current_encrypted::fixture_policy_fence(Some(book));
    pg(
        url,
        &format!(
            "UPDATE books SET guest_read_mode='login_preview',
             guest_open_through_chapter_no=0,guest_policy_revision=guest_policy_revision+1
             WHERE id={book}"
        ),
    );
    assert!(matches!(
        read(FreeAssetAccess::Current(None)).await,
        Err(DeliveryError::Hidden)
    ));
    assert!(matches!(
        read(FreeAssetAccess::Current(Some(&[0; 32]))).await,
        Err(DeliveryError::Hidden)
    ));
    assert!(matches!(
        issue(FreeAssetAccess::Current(Some(&digest))).await,
        Err(DeliveryError::Denied)
    ));
    assert!(current_body(None).await.unwrap().is_none());
    assert_eq!(
        current_body(Some(&digest)).await.unwrap().as_deref(),
        Some(TEXT)
    );
    let restricted = read(FreeAssetAccess::Current(Some(&digest))).await.unwrap();
    assert_eq!(restricted.media_type, "image/png");
    assert_eq!(restricted.bytes, expected_png);
    browser::verify(&http, pinned, &browser_token, "restricted").await;
    assert_eq!(
        http_get(&http, &path, None, false).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_image(
        http_get(&http, &path, Some(&token), false).await,
        &expected_png,
    )
    .await;
    assert_eq!(
        http_get(&http, &path, Some(&token), true).await.status(),
        StatusCode::FORBIDDEN
    );
    for request in [
        Request::builder().method("HEAD").uri(&path),
        Request::builder()
            .uri(&path)
            .header(header::IF_RANGE, "\"old\""),
        Request::builder().uri(&path).header("purpose", "prefetch"),
        Request::builder()
            .uri(&path)
            .header("sec-purpose", "prefetch;prerender"),
        Request::builder()
            .uri(&path)
            .header("sec-fetch-site", "cross-site"),
        Request::builder()
            .uri(&path)
            .header(header::ORIGIN, "https://foreign.example"),
    ] {
        let response = http
            .clone()
            .oneshot(
                request
                    .header(header::COOKIE, format!("tor-dev-session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert!(to_bytes(response.into_body(), 8192)
            .await
            .unwrap()
            .is_empty());
    }
    let (revoked_actor, revoked_token) =
        user(&accounts, "drop-u-image-revoked@tor-ci.example").await;
    let revoked = session_token_digest(&revoked_token);
    pg(
        url,
        &format!("UPDATE sessions SET revoked_at=now() WHERE user_id={revoked_actor}"),
    );
    assert!(matches!(
        read(FreeAssetAccess::Current(Some(&revoked))).await,
        Err(DeliveryError::Hidden)
    ));
    pg(
        url,
        &format!(
            "UPDATE books SET guest_read_mode='open',
             guest_policy_revision=guest_policy_revision+1 WHERE id={book}"
        ),
    );
    super::drop_u_current_encrypted::fixture_policy_fence(None);
    let (inflight_actor, inflight_token) =
        user(&accounts, "drop-u-image-inflight@tor-ci.example").await;
    let revoked_during_read = tor_web::free_reader_http::with_encrypted_single_reader_and_assets(
        base_app.clone(),
        accounts.clone(),
        false,
        ORIGIN.to_owned(),
        image_source.clone(),
        ENDPOINT.to_owned(),
        (
            image_source.clone(),
            Arc::new(ImageWitness {
                source: image_source.clone(),
                effect: ImageEffect::Revoke {
                    url: url.to_owned(),
                    actor: inflight_actor,
                },
            }),
        ),
    )
    .unwrap();
    let denied = http_get(&revoked_during_read, &path, Some(&inflight_token), false).await;
    assert_eq!(denied.status(), StatusCode::NOT_FOUND);
    assert_eq!(denied.headers()[header::CACHE_CONTROL], "no-store");
    assert!(to_bytes(denied.into_body(), 8192).await.unwrap().is_empty());
    assert_eq!(
        accounts
            .active_session_user(&session_token_digest(&inflight_token))
            .await
            .unwrap(),
        None
    );
    let guest = issue(FreeAssetAccess::Current(None)).await.unwrap();
    assert_eq!(guest.schema, "tor.free_asset_delivery.v1");
    assert_eq!(guest.version_id, pinned.version_id.wire());
    assert_eq!(guest.object_id, asset.as_str());
    assert_eq!(
        guest.content.object_sha256,
        hex::encode(image_before.object.sha256_ciphertext)
    );
    decrypt_png(&guest.content);
    library.add_book(reader, book).await.unwrap();
    library.add_book(other, book).await.unwrap();
    assert!(saved_body(&digest).await.unwrap().is_none());
    assert_eq!(
        issue(FreeAssetAccess::Saved(&digest)).await.unwrap_err(),
        DeliveryError::Hidden
    );
    capture
        .issue_intent(
            reader,
            chapter,
            pinned.version_id.get(),
            current.plaintext_sha256,
        )
        .await
        .unwrap();
    assert!(capture
        .record_confirmed_for_session(
            reader,
            chapter,
            pinned.version_id.get(),
            &hex::encode(current.plaintext_sha256),
            Some(&digest)
        )
        .await
        .unwrap());
    assert_eq!(
        issue(FreeAssetAccess::Saved(&foreign)).await.unwrap_err(),
        DeliveryError::Hidden
    );
    tariff_illustrated::close_after_save(url, owner, book, pinned, store, kek).await;
    assert_eq!(
        issue(FreeAssetAccess::Current(None)).await.unwrap_err(),
        DeliveryError::Hidden
    );
    assert!(matches!(
        read(FreeAssetAccess::Current(None)).await,
        Err(DeliveryError::Hidden)
    ));
    let saved_path = format!("{path}&mode=saved");
    assert_eq!(
        http_get(&http, &path, Some(&token), false).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_image(
        http_get(&http, &saved_path, Some(&token), false).await,
        &expected_png,
    )
    .await;
    assert_eq!(
        http_get(&http, &saved_path, Some(&other_token), false)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    browser::verify(&http, pinned, &token, "saved").await;
    let saved_body_path = format!(
        "/api/v1/chapters/{chapter}/free-grant?mode=saved&version_id={}&format=source",
        pinned.version_id.get()
    );
    let response = http_get(&http, &saved_body_path, Some(&token), false).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        response.headers()["x-tor-free-version-id"],
        pinned.version_id.wire().as_str()
    );
    assert_eq!(
        response.headers()["x-tor-free-sha256"],
        hex::encode(current.plaintext_sha256).as_str()
    );
    assert_eq!(
        to_bytes(response.into_body(), 200_000)
            .await
            .unwrap()
            .as_ref(),
        TEXT.as_bytes()
    );
    for unauthorized in [None, Some(other_token.as_str())] {
        assert_eq!(
            http_get(&http, &saved_body_path, unauthorized, false)
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
    }
    assert!(current_body(None).await.unwrap().is_none());
    assert!(saved_body(&foreign).await.unwrap().is_none());
    let (exact_text, exact_hash) = saved_body(&digest).await.unwrap().unwrap();
    assert_eq!(exact_text, TEXT);
    assert_eq!(exact_hash, current.plaintext_sha256);
    let saved_source = read(FreeAssetAccess::Saved(&digest)).await.unwrap();
    assert_eq!(saved_source.bytes, expected_png);
    assert!(matches!(
        read(FreeAssetAccess::Saved(&foreign)).await,
        Err(DeliveryError::Hidden)
    ));
    let retained = issue(FreeAssetAccess::Saved(&digest)).await.unwrap();
    assert_eq!(retained.version_id, guest.version_id);
    assert_eq!(retained.content.object_sha256, guest.content.object_sha256);
    decrypt_png(&retained.content);
    assert_eq!(
        scalar(
            url,
            &format!("SELECT count(*) FROM chapter_versions WHERE chapter_id={chapter}")
        ),
        1
    );
    pg(
        url,
        &format!("UPDATE books SET admin_hold=true WHERE id={book}"),
    );
    assert_eq!(
        issue(FreeAssetAccess::Saved(&digest)).await.unwrap_err(),
        DeliveryError::Hidden
    );
    assert!(saved_body(&digest).await.unwrap().is_none());
    pg(
        url,
        &format!("UPDATE books SET admin_hold=false WHERE id={book}"),
    );
    pg(
        url,
        &format!("UPDATE sessions SET revoked_at=now() WHERE user_id={reader}"),
    );
    assert_eq!(
        issue(FreeAssetAccess::Saved(&digest)).await.unwrap_err(),
        DeliveryError::Hidden
    );
    assert!(matches!(
        read(FreeAssetAccess::Saved(&digest)).await,
        Err(DeliveryError::Hidden)
    ));
    assert_eq!(
        http_get(&http, &saved_body_path, Some(&token), false)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert!(saved_body(&digest).await.unwrap().is_none());
    println!("DROP_U_IMAGE_BEARING_BODY_EXACT_CURRENT_SAVED_OK");
    println!("DROP_U_FREE_ASSET_EXACT_CURRENT_SAVED_CIPHERTEXT_OK");
    println!("DROP_U_FREE_ASSET_VERIFIED_SERVER_SOURCE_OK");
    assert_eq!(
        http_get(&http, &saved_path, Some(&token), false)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    println!("DROP_U_FREE_ASSET_SAME_ORIGIN_HTTP_OK");
    println!("DROP_U_TARIFF_SAVED_ILLUSTRATED_BROWSER_OK");
}

async fn http_get(app: &Router, path: &str, token: Option<&str>, range: bool) -> Response {
    let mut request = Request::builder().uri(path);
    if let Some(token) = token {
        request = request.header(header::COOKIE, format!("tor-dev-session={token}"));
    }
    if range {
        request = request.header(header::RANGE, "bytes=0-5");
    }
    app.clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

async fn assert_image(response: Response, expected: &[u8]) {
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
        expected
    );
}

fn decrypt_png<T: serde::Serialize + ?Sized>(content: &T) {
    #[derive(serde::Serialize)]
    struct Input<'a, T: ?Sized> {
        content: &'a T,
        png: &'static str,
    }
    const VERIFY: &str = r#"
const {readFileSync}=require('node:fs');
const {webcrypto,createHash}=require('node:crypto');
(async()=>{
  const {content:c,png}=JSON.parse(readFileSync(0,'utf8'));
  if(new URL(c.ciphertext_url).origin!=='http://127.0.0.1:9000') throw 0;
  const r=await fetch(c.ciphertext_url);
  if(!r.ok||c.codec!=='none') throw 0;
  const bytes=Buffer.from(await r.arrayBuffer());
  if(createHash('sha256').update(bytes).digest('hex')!==c.object_sha256) throw 0;
  const norm=x=>Buffer.from(x,'base64url');
  const k=await webcrypto.subtle.importKey('raw',norm(c.dek_b64u),'AES-GCM',false,['decrypt']);
  const clear=Buffer.from(await webcrypto.subtle.decrypt(
    {name:'AES-GCM',iv:norm(c.nonce_b64u),additionalData:norm(c.aad_b64u)},k,bytes));
  if(!clear.equals(Buffer.from(png,'hex'))) throw 0;
})().catch(()=>process.exitCode=1);
"#;
    let mut child = Command::new("node")
        .args(["-e", VERIFY])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    {
        let mut input = child.stdin.take().unwrap();
        serde_json::to_writer(&mut input, &Input { content, png: PNG }).unwrap();
    }
    assert!(
        child.wait().unwrap().success(),
        "exact image ciphertext must decrypt"
    );
}
