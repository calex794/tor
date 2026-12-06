//! FND-00d: real MinIO + PG18 bodyless paid V1/V2 under the existing paid_author_pg harness.
use super::*;

#[tokio::test]
#[ignore = "requires disposable PG18 and local isolated MinIO"]
async fn fnd00d_bodyless_writer_recovers_from_s3_outage_and_keeps_paid_v1_after_v2() {
    let url = env::var("TEST_DATABASE_URL").expect("CI isolated database");
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("/tor_ci"));
    assert_eq!(env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(env::var("TOR_TEST_S3_ENDPOINT").as_deref(), Ok(ENDPOINT));
    const BUCKET_BODYLESS: &str = "tor-private-paid-bodyless-ci";
    let config = aws_sdk_s3::Config::builder()
        .behavior_version(BehaviorVersion::latest())
        .region(Region::new("us-east-1"))
        .credentials_provider(Credentials::new(
            env::var("TOR_TEST_S3_ACCESS_KEY").unwrap(),
            env::var("TOR_TEST_S3_SECRET_KEY").unwrap(),
            None,
            None,
            "local-paid-bodyless",
        ))
        .endpoint_url(ENDPOINT)
        .force_path_style(true)
        .retry_config(RetryConfig::standard().with_max_attempts(1))
        .build();
    let client = Client::from_conf(config);
    client
        .create_bucket()
        .bucket(BUCKET_BODYLESS)
        .send()
        .await
        .unwrap();
    #[cfg(feature = "s3-free")]
    let free_store = tor_storage::repositories::free_chapter_s3::S3FreeChapterStore::new(
        client.clone(),
        BUCKET_BODYLESS.to_owned(),
    )
    .unwrap();
    let store = S3PrivateStore::new(client, BUCKET_BODYLESS.to_owned()).unwrap();
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool();
    let accounts = PgAccounts::from_pool(pool.clone());
    let (owner, _) = user(&accounts, "fnd00d-bodyless-paid-owner@example.invalid").await;
    let (buyer, _) = user(&accounts, "fnd00d-legacy-buyer@example.invalid").await;
    let book: i64 = pg(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:fnd00d-paid-author','ru','S3-only paid author','public',{owner},'basic')
             RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let ring = Arc::new(
        ContentKeyring::with_v2(
            Arc::new(ContentKek::from_bytes([0x61; 32])),
            Arc::new(ContentKek::from_bytes([0x62; 32])),
        )
        .unwrap()
        .with_active_id("content-kek-v2")
        .unwrap(),
    );
    let unavailable = PgPaidAuthorPublisher::new(
        catalog.clone(),
        UnavailableStore,
        ring.clone(),
        BUCKET_BODYLESS.to_owned(),
    )
    .unwrap();
    let writer = PgPaidAuthorPublisher::new(
        catalog.clone(),
        store.clone(),
        ring,
        BUCKET_BODYLESS.to_owned(),
    )
    .unwrap();
    let body_v1 = "Paid V1: доступ после проверки S3";
    let command_v1 = generate_session_token();
    let new_chapter = save_chapter(SaveChapterRequest {
        book_id: book as u64,
        chapter_id: None,
        number: 1,
        expected_revision: 0,
        title: "Private paid bodyless",
        body: body_v1,
        access: "paid",
        price_amount: 250,
        command_key: &command_v1,
    })
    .unwrap();
    assert_eq!(
        unavailable.publish_bodyless(owner, &new_chapter).await,
        Err(AuthorError::Unavailable),
        "a real S3 outage cannot expose the reserved B edition"
    );
    let pending: String = pg(
        &url,
        &format!(
            "SELECT c.visibility || '|' || count(v.id) || '|' ||
                count(v.body_markdown) FROM chapters c
             JOIN chapter_versions v ON v.chapter_id=c.id
             WHERE c.book_id={book} GROUP BY c.visibility"
        ),
    );
    assert_eq!(
        pending, "draft|1|0",
        "failed upload stores zero paid Markdown"
    );
    writer.publish_bodyless(owner, &new_chapter).await.unwrap();
    writer.publish_bodyless(owner, &new_chapter).await.unwrap();
    let current: String = pg(
        &url,
        &format!(
            "SELECT c.id || '|' || p.version_id || '|' || o.kek_id
             FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id
             JOIN chapter_versions v ON v.id=p.version_id
             JOIN storage_objects o ON o.id=v.storage_object_id
             WHERE c.book_id={book}"
        ),
    );
    let cols = current.split('|').collect::<Vec<_>>();
    assert_eq!(cols.len(), 3);
    let chapter_id: i64 = cols[0].parse().unwrap();
    let v1_id: i64 = cols[1].parse().unwrap();
    assert_eq!(cols[2], "content-kek-v2");
    let v1 = ChapterVersionRef {
        chapter_id: PositiveId::new(chapter_id).unwrap(),
        version_id: PositiveId::new(v1_id).unwrap(),
    };
    let version_port = PgPaidStorage::new(pool.clone());
    #[cfg(feature = "s3-free")]
    verify_opening_source(
        &catalog,
        &url,
        book,
        v1,
        body_v1,
        free_store,
        BUCKET_BODYLESS,
    )
    .await;

    let encrypted_v1 = version_port.encrypted_chapter(v1).await.unwrap().unwrap();
    assert!(store.get_verified(&encrypted_v1.object).await.is_ok());
    assert!(!store
        .get_verified(&encrypted_v1.object)
        .await
        .unwrap()
        .windows(body_v1.len())
        .any(|bytes| bytes == body_v1.as_bytes()));

    let body_v2 = "Paid V2: покупатель V1 сохраняет историю";
    let command_v2 = generate_session_token();
    let edit = save_chapter(SaveChapterRequest {
        book_id: book as u64,
        chapter_id: Some(chapter_id as u64),
        number: 1,
        expected_revision: 1,
        title: "Private paid bodyless",
        body: body_v2,
        access: "paid",
        price_amount: 250,
        command_key: &command_v2,
    })
    .unwrap();
    writer.publish_edit_bodyless(owner, &edit).await.unwrap();
    writer.publish_edit_bodyless(owner, &edit).await.unwrap();
    let current_v2: i64 = pg(
        &url,
        &format!("SELECT p.version_id FROM chapter_publications p WHERE p.chapter_id={chapter_id}"),
    )
    .parse()
    .unwrap();
    assert_ne!(v1_id, current_v2);
    let v2 = ChapterVersionRef {
        chapter_id: PositiveId::new(chapter_id).unwrap(),
        version_id: PositiveId::new(current_v2).unwrap(),
    };
    assert!(version_port.encrypted_chapter(v1).await.unwrap().is_some());
    let v2_object = version_port.encrypted_chapter(v2).await.unwrap().unwrap();
    assert_ne!(encrypted_v1.object.object_id, v2_object.object.object_id);
    assert!(store.get_verified(&v2_object.object).await.is_ok());
    let snapshot: String = pg(
        &url,
        &format!(
            "SELECT count(*) || '|' || count(body_markdown) || '|' ||
              count(DISTINCT storage_object_id) FROM chapter_versions
             WHERE chapter_id={chapter_id}"
        ),
    );
    assert_eq!(
        snapshot, "2|0|2",
        "paid V1/V2 must have distinct S3 objects and no Markdown in PG"
    );
    assert_eq!(
        writer.publish_bodyless(owner, &new_chapter).await,
        Err(AuthorError::Conflict),
        "a replay of old V1 must fail closed instead of reverting the current V2"
    );
    let recheck: i64 = pg(
        &url,
        &format!("SELECT version_id FROM chapter_publications WHERE chapter_id={chapter_id}"),
    )
    .parse()
    .unwrap();
    assert_eq!(recheck, current_v2);

    // Upgrade with retained historical data: legacy paid V1 keeps its
    // PostgreSQL body and purchased entitlement; newly edited V2 is S3-only.
    // Do not retroactively mutate a bought legacy version during cutover.
    let legacy_command = generate_session_token();
    let legacy_create = save_chapter(SaveChapterRequest {
        book_id: book as u64,
        chapter_id: None,
        number: 2,
        expected_revision: 0,
        title: "Retained legacy paid V1",
        body: "Legacy paid text retained for the historical buyer",
        access: "paid",
        price_amount: 190,
        command_key: &legacy_command,
    })
    .unwrap();
    writer.publish(owner, &legacy_create).await.unwrap();
    let legacy_ids = pg(
        &url,
        &format!(
            "SELECT c.id || '|' || p.version_id
             FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id
             WHERE c.book_id={book} AND c.chapter_no=2"
        ),
    );
    let ids = legacy_ids.split('|').collect::<Vec<_>>();
    assert_eq!(ids.len(), 2);
    let legacy_chapter: i64 = ids[0].parse().unwrap();
    let legacy_v1: i64 = ids[1].parse().unwrap();
    let purchase: i64 = pg(
        &url,
        &format!(
            "INSERT INTO chapter_purchase_facts
               (user_id,chapter_id,version_id,settlement_reference,amount_minor,currency)
             VALUES({buyer},{legacy_chapter},{legacy_v1},
                    'fnd00-legacy-v1-{legacy_chapter}',190,'RUB')
             RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let upgraded_command = generate_session_token();
    let upgrade = save_chapter(SaveChapterRequest {
        book_id: book as u64,
        chapter_id: Some(legacy_chapter as u64),
        number: 2,
        expected_revision: 1,
        title: "Retained legacy paid V1",
        body: "New S3-only V2 after a historical purchased V1",
        access: "paid",
        price_amount: 190,
        command_key: &upgraded_command,
    })
    .unwrap();
    writer.publish_edit_bodyless(owner, &upgrade).await.unwrap();
    writer.publish_edit_bodyless(owner, &upgrade).await.unwrap();
    let upgraded_version: i64 = pg(
        &url,
        &format!("SELECT version_id FROM chapter_publications WHERE chapter_id={legacy_chapter}"),
    )
    .parse()
    .unwrap();
    assert_ne!(upgraded_version, legacy_v1);
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) || '|' || count(body_markdown) || '|' ||
                        count(DISTINCT storage_object_id)
                 FROM chapter_versions WHERE chapter_id={legacy_chapter}"
            ),
        ),
        "2|1|2",
        "legacy purchased V1 is retained while new V2 has no PG Markdown"
    );
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT CASE WHEN tor_purchase_version_readable(
                    {buyer},{purchase},{legacy_chapter},{legacy_v1}
                 ) THEN 'yes' ELSE 'no' END"
            ),
        ),
        "yes",
        "buyer must retain the original pinned legacy V1 after S3-only V2"
    );
    assert!(version_port
        .encrypted_chapter(ChapterVersionRef {
            chapter_id: PositiveId::new(legacy_chapter).unwrap(),
            version_id: PositiveId::new(legacy_v1).unwrap(),
        })
        .await
        .unwrap()
        .is_some());
}

#[cfg(feature = "s3-free")]
async fn verify_opening_source(
    catalog: &PgCatalog,
    url: &str,
    book: i64,
    current: ChapterVersionRef,
    body: &str,
    store: tor_storage::repositories::free_chapter_s3::S3FreeChapterStore,
    bucket: &str,
) {
    use tor_books::repositories::{free_s3_publish::PgFreeS3Publication, postgres::PgAuthoring};
    use tor_storage::services::free_chapter::{FreeChapterObject, FreeChapterStore};
    use tor_web::free_author_publish::PgFreeAuthorPublisher;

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
    use std::io::Write;
    writeln!(
        std::io::stdout().lock(),
        "ENOT_OPENING_SINGLE_VERIFIED_EXACT_PRIVATE_BYTES_WITHOUT_PUBLICATION_OK"
    )
    .unwrap();
}
