//! Real S065 private image fixture: a verified MinIO object bound to the exact
//! unreleased V1 before B publishes the chapter. Only disposable CI services.
use super::*;
use tor_books::repositories::paid_assets::PgPaidAssets;
use tor_storage::services::crypto::{seal_asset_with_keyring, ContentKeyring};

pub(super) const ASSET_OBJECT_ID: &str = "f0c0e034-2026-4034-8034-000000000036";

pub(super) async fn upload_exact_v1_image(
    catalog: &PgCatalog,
    s3: &S3PrivateStore,
    kek: Arc<ContentKek>,
    author: i64,
    pinned: ChapterVersionRef,
) {
    // One valid opaque 1x1 RGBA PNG; its bytes exist only encrypted in MinIO.
    const PNG_HEX: &str = concat!(
        "89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c4890000000d49444154",
        "789c63f8cfc0f01f00050001ff89993d1d0000000049454e44ae426082"
    );
    let pool = catalog.pool();
    let png = hex::decode(PNG_HEX).expect("fixed one-pixel CI PNG");
    let ring = Arc::new(ContentKeyring::v1_only(kek));
    let id = ObjectId::parse(ASSET_OBJECT_ID).unwrap();
    let sealed = seal_asset_with_keyring(pinned, id.clone(), &png, "image/png", &ring).unwrap();
    let registry = PgStorageRegistry::new(pool.clone());
    let reference = registry
        .reserve_pending_asset(&sealed, &ring, BUCKET)
        .await
        .unwrap();
    let receipt = upload_and_verify(s3, &reference, &sealed.ciphertext)
        .await
        .unwrap();
    registry.mark_ready(&receipt).await.unwrap();
    PgPaidAssets::new(pool.clone())
        .attach_prepared(author, pinned, 1, "image/png", &id)
        .await
        .unwrap();
}

pub(super) async fn assert_paid_opening_provenance(
    catalog: &PgCatalog,
    book: i64,
    pinned: ChapterVersionRef,
) {
    // The metadata gate uses the existing exact-version AAD for the real PNG.
    let mut tx = catalog.pool().begin().await.unwrap();
    PgPaidStorage::check_paid_opening_archive_provenance(&mut tx, book, pinned)
        .await
        .unwrap();
    tx.rollback().await.unwrap();
}

#[cfg(feature = "s3-free")]
#[tokio::test]
#[ignore = "requires disposable PG18 and local isolated MinIO"]
async fn enot_opening_single_stages_exact_text_without_releasing_it() {
    use tor_books::services::authoring::{save_chapter, SaveChapterRequest};
    use tor_storage::repositories::free_chapter_s3::S3FreeChapterStore;
    use tor_web::PgPaidAuthorPublisher;

    let url = env::var("TEST_DATABASE_URL").expect("CI isolated database");
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("@127.0.0.1:5432/tor_ci"));
    assert_eq!(env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(env::var("TOR_TEST_S3_ENDPOINT").as_deref(), Ok(ENDPOINT));
    const BUCKET_OPENING: &str = "tor-private-opening-single-ci";
    let client = Client::from_conf(
        aws_sdk_s3::Config::builder()
            .behavior_version(BehaviorVersion::latest())
            .region(Region::new("us-east-1"))
            .credentials_provider(Credentials::new(
                env::var("TOR_TEST_S3_ACCESS_KEY").unwrap(),
                env::var("TOR_TEST_S3_SECRET_KEY").unwrap(),
                None,
                None,
                "local-opening-single",
            ))
            .endpoint_url(ENDPOINT)
            .force_path_style(true)
            .retry_config(RetryConfig::standard().with_max_attempts(1))
            .build(),
    );
    client
        .create_bucket()
        .bucket(BUCKET_OPENING)
        .send()
        .await
        .unwrap();
    let free_store = S3FreeChapterStore::new(client.clone(), BUCKET_OPENING.into()).unwrap();
    let paid_store = S3PrivateStore::new(client.clone(), BUCKET_OPENING.into()).unwrap();
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let accounts = PgAccounts::from_pool(catalog.pool());
    let (owner, _) = user(&accounts, "opening-single-owner@tor-ci.example").await;
    let book = scalar(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:opening-single-source','ru','Opening staging','public',{owner},'basic')
             RETURNING id"
        ),
    );
    let ring = Arc::new(ContentKeyring::v1_only(Arc::new(ContentKek::from_bytes(
        [0x69; 32],
    ))));
    let writer =
        PgPaidAuthorPublisher::new(catalog.clone(), paid_store, ring, BUCKET_OPENING.into())
            .unwrap();
    let body = "Exact PAID source for independent verification";
    let request = save_chapter(SaveChapterRequest {
        book_id: book as u64,
        chapter_id: None,
        number: 1,
        expected_revision: 0,
        title: "Verified opening text",
        body,
        access: "paid",
        price_amount: 250,
        command_key: &generate_session_token(),
    })
    .unwrap();
    writer.publish_bodyless(owner, &request).await.unwrap();
    let chapter = scalar(
        &url,
        &format!("SELECT id FROM chapters WHERE book_id={book} AND chapter_no=1"),
    );
    let version = scalar(
        &url,
        &format!("SELECT version_id FROM chapter_publications WHERE chapter_id={chapter}"),
    );
    let current = ChapterVersionRef {
        chapter_id: PositiveId::new(chapter).unwrap(),
        version_id: PositiveId::new(version).unwrap(),
    };
    verify_opening_source(
        &catalog,
        &url,
        book,
        current,
        body,
        (free_store, client),
        BUCKET_OPENING,
    )
    .await;
}

#[cfg(feature = "s3-free")]
async fn verify_opening_source(
    catalog: &PgCatalog,
    url: &str,
    book: i64,
    current: ChapterVersionRef,
    body: &str,
    storage: (
        tor_storage::repositories::free_chapter_s3::S3FreeChapterStore,
        Client,
    ),
    bucket: &str,
) {
    use tor_books::{
        repositories::{free_s3_publish::PgFreeS3Publication, postgres::PgAuthoring},
        services::authoring::AuthorError,
    };
    use tor_storage::services::free_chapter::{FreeChapterObject, FreeChapterStore};
    use tor_web::free_author_publish::PgFreeAuthorPublisher;

    let (store, client) = storage;
    let pool = catalog.pool();
    let now: i64 = pg(url, "SELECT extract(epoch FROM clock_timestamp())::bigint")
        .parse()
        .unwrap();
    let target = (now / 60) * 60 - 60;
    let mut tx = pool.begin().await.unwrap();
    PgPaidStorage::check_paid_opening_archive_provenance(&mut tx, book, current)
        .await
        .unwrap();
    PgAuthoring::persist_paid_opening_slot(&mut tx, book, 1, target, 1)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let scheduler = PgAuthoring::new(pool.clone());
    let claim = scheduler
        .claim_paid_opening_slot_at(now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claim.book_id, book);
    let mut tx = pool.begin().await.unwrap();
    let reserved = PgPaidStorage::reserve_paid_opening_free_version(&mut tx, &claim, current)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let publisher = PgFreeAuthorPublisher::new(
        PgFreeS3Publication::new(pool.clone()),
        store.clone(),
        bucket.into(),
    )
    .unwrap();
    assert_eq!(
        publisher
            .stage_paid_opening_single_text(&claim, current, reserved, "different text")
            .await,
        Err(AuthorError::Conflict)
    );
    for _ in 0..2 {
        publisher
            .stage_paid_opening_single_text(&claim, current, reserved, body)
            .await
            .unwrap();
    }
    let object =
        FreeChapterObject::for_markdown(current.chapter_id.get(), reserved.get(), body).unwrap();
    assert_eq!(store.get_verified(&object).await.unwrap(), body.as_bytes());
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT (SELECT count(*) FROM book_paid_opening_verified_single_sources WHERE reserved_free_version_id={} AND content_sha256=decode('{}','hex') AND size_bytes={}),
                        (SELECT count(*) FROM chapter_versions WHERE id={}),
                        (SELECT count(*) FROM free_chapter_storage_objects WHERE version_id={}),
                        (SELECT verified_chapters FROM book_paid_free_opening_slots WHERE book_id={book}),
                        (SELECT access_level FROM chapters WHERE id={})",
                reserved.get(),
                hex::encode(object.sha256()),
                object.size_bytes(),
                reserved.get(),
                reserved.get(),
                current.chapter_id.get()
            ),
        ),
        "1|0|0|0|paid"
    );
    let (tx, _) = publisher
        .lock_fresh_paid_opening_single_source(&claim, current, reserved)
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    client
        .delete_object()
        .bucket(bucket)
        .key(object.key())
        .send()
        .await
        .unwrap();
    assert!(matches!(
        publisher
            .lock_fresh_paid_opening_single_source(&claim, current, reserved)
            .await,
        Err(AuthorError::Unavailable)
    ));
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT (SELECT count(*) FROM book_paid_opening_verified_single_sources WHERE reserved_free_version_id={}),
                        (SELECT count(*) FROM free_chapter_storage_objects WHERE version_id={}),
                        (SELECT verified_chapters FROM book_paid_free_opening_slots WHERE book_id={book}),
                        (SELECT access_level FROM chapters WHERE id={}),
                        (SELECT version_id FROM chapter_publications WHERE chapter_id={})",
                reserved.get(),
                reserved.get(),
                current.chapter_id.get(),
                current.chapter_id.get(),
            ),
        ),
        format!("1|0|0|paid|{}", current.version_id.get())
    );
    publisher
        .stage_paid_opening_single_text(&claim, current, reserved, body)
        .await
        .unwrap();
    let (tx, fresh) = publisher
        .lock_fresh_paid_opening_single_source(&claim, current, reserved)
        .await
        .unwrap();
    assert_eq!(&fresh.sha256, object.sha256());
    assert_eq!(fresh.size_bytes, object.size_bytes());
    tx.rollback().await.unwrap();
    let mut tx = pool.begin().await.unwrap();
    PgPaidStorage::check_paid_opening_archive_provenance(&mut tx, book, current)
        .await
        .unwrap();
    assert!(
        PgAuthoring::invalidate_paid_opening_slot(&mut tx, book, 1, target)
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
    assert_eq!(
        publisher
            .stage_paid_opening_single_text(&claim, current, reserved, body)
            .await,
        Err(AuthorError::Conflict)
    );
    assert!(matches!(
        publisher
            .lock_fresh_paid_opening_single_source(&claim, current, reserved)
            .await,
        Err(AuthorError::Conflict)
    ));
    use std::io::Write;
    writeln!(
        std::io::stdout().lock(),
        "ENOT_OPENING_SINGLE_VERIFIED_EXACT_PRIVATE_BYTES_WITHOUT_PUBLICATION_OK"
    )
    .unwrap();
    writeln!(
        std::io::stdout().lock(),
        "ENOT_OPENING_SINGLE_REQUIRES_LIVE_GET_AFTER_OBJECT_LOSS_OK"
    )
    .unwrap();
}
