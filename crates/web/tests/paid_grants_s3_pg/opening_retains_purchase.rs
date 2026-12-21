//! Disposable real checkout and object retrieval across a fixture conversion.
use super::*;
use std::process::Stdio;
use tor_books::repositories::{
    free_s3_publish::PgFreeS3Publication, paid_assets::PgPaidAssets, postgres::PgAuthoring,
};
use tor_commerce::{
    domain::money::{
        CheckoutError, CheckoutRepository, IdempotencyKey, MoneyMinor, PurchaseCommand, WalletId,
    },
    repositories::checkout::PgCheckout,
};
use tor_storage::{
    repositories::free_chapter_s3::S3FreeChapterStore,
    services::crypto::{seal_asset, ContentKeyring},
};
use tor_web::free_author_publish::PgFreeAuthorPublisher;

#[path = "drop_u_current_encrypted.rs"]
mod drop_u_current_encrypted;
#[path = "drop_u_encrypted_assets.rs"]
mod drop_u_encrypted_assets;
#[path = "drop_u_tariff_scheduled.rs"]
mod drop_u_tariff_scheduled;
#[path = "opening_checkout_race.rs"]
mod opening_checkout_race;
#[path = "opening_superseded_bound.rs"]
mod opening_superseded_bound;
#[path = "opening_trusted_source.rs"]
mod opening_trusted_source;
#[path = "opening_two_configured.rs"]
mod opening_two_configured;

const STORE: &str = "tor-opening-history-ci";
const IMAGE: &str = "a18bf0c4-2026-4050-8354-000000000003";
const TEXT_V1: &str =
    "Купленная редакция А😀Б\n\n![Иллюстрация](asset:a18bf0c4-2026-4050-8354-000000000003)";
const TEXT_V2: &str = "Новая бесплатная редакция\n\nДругой текст.";
const PNG: &str = concat!(
    "89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c4890000000d49444154",
    "789c63f8cfc0f01f00050001ff89993d1d0000000049454e44ae426082"
);

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable PG18, loopback MinIO and Node WebCrypto"]
async fn enot_opening_retains_purchased_text_and_png_from_prior_version() {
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
                "enot-opening-history-ci",
            ))
            .endpoint_url(ENDPOINT)
            .force_path_style(true)
            .retry_config(RetryConfig::standard().with_max_attempts(1))
            .build(),
    );
    client.create_bucket().bucket(STORE).send().await.unwrap();
    let free_store = S3FreeChapterStore::new(client.clone(), STORE.to_owned()).unwrap();
    let paid_store = S3PrivateStore::new(client, STORE.to_owned()).unwrap();
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool().clone();
    let accounts = PgAccounts::from_pool(pool.clone());
    let (owner, owner_session) = user(&accounts, "opening-history-owner@tor-ci.example").await;
    let (buyer, session) = user(&accounts, "opening-history-buyer@tor-ci.example").await;
    let (outsider_id, outsider) = user(&accounts, "opening-history-outsider@tor-ci.example").await;
    let csrf = generate_session_token();
    pg(
        &url,
        &format!("INSERT INTO reader_wallet_accounts(user_id,balance_minor,currency) VALUES({buyer},600,'RUB'),({outsider_id},600,'RUB')"),
    );
    let book = scalar(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:opening-history','ru','Opening history','public',{owner},'basic') RETURNING id"
        ),
    );
    let chapter = scalar(
        &url,
        &format!(
            "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
             VALUES({book},1,'Opening witness','public','paid',175) RETURNING id"
        ),
    );
    let kek = Arc::new(ContentKek::from_bytes([0x83; 32]));
    let registry = PgStorageRegistry::new(pool.clone());
    let original = write_encrypted_edition(
        (&registry, &paid_store, &kek),
        &url,
        (chapter, 1, TEXT_V1, "a18bf0c4-2026-4050-8354-000000000001"),
    )
    .await;
    let image_id = ObjectId::parse(IMAGE).unwrap();
    let image = seal_asset(
        original.0,
        image_id.clone(),
        &hex::decode(PNG).unwrap(),
        "image/png",
        &kek,
    )
    .unwrap();
    let ring = ContentKeyring::v1_only(kek.clone());
    let image_ref = registry
        .reserve_pending_asset(&image, &ring, STORE)
        .await
        .unwrap();
    let receipt = upload_and_verify(&paid_store, &image_ref, &image.ciphertext)
        .await
        .unwrap();
    registry.mark_ready(&receipt).await.unwrap();
    PgPaidAssets::new(pool.clone())
        .attach_prepared(owner, original.0, 1, "image/png", &image_id)
        .await
        .unwrap();
    let books = PgPaidStorage::new(pool.clone());
    books
        .attach_verified_and_publish(
            owner,
            book,
            original.0,
            &original.1,
            PaidPublication::Publish {
                expected_current: None,
            },
        )
        .await
        .unwrap();
    let signer = PgPrivateDelivery::new(
        pool.clone(),
        paid_store.clone(),
        kek.clone(),
        STORE.to_owned(),
    )
    .unwrap();
    let app = tor_web::router_with_postgres_reading_auth_paid_grants_browser(
        catalog,
        PgReader::new(pool.clone()),
        accounts.clone(),
        false,
        ORIGIN.to_owned(),
        (Arc::new(signer), ENDPOINT.to_owned()),
        None,
    )
    .unwrap()
    .merge(
        tor_web::free_reader_http::router(
            accounts.clone(),
            false,
            ORIGIN.to_owned(),
            free_store.clone(),
            STORE.to_owned(),
            ENDPOINT.to_owned(),
        )
        .unwrap(),
    );
    let v1 = original.0.version_id.get();
    let purchase = buy_v1(&app, &url, (chapter, buyer, v1), (&session, &csrf)).await;
    let updated = write_encrypted_edition(
        (&registry, &paid_store, &kek),
        &url,
        (chapter, 2, TEXT_V2, "a18bf0c4-2026-4050-8354-000000000002"),
    )
    .await;
    books
        .attach_verified_and_publish(
            owner,
            book,
            updated.0,
            &updated.1,
            PaidPublication::Publish {
                expected_current: Some(v1),
            },
        )
        .await
        .unwrap();
    let publisher = PgFreeAuthorPublisher::new(
        PgFreeS3Publication::new(pool.clone()),
        free_store,
        STORE.to_owned(),
    )
    .unwrap();
    let current_time = scalar(&url, "SELECT extract(epoch FROM clock_timestamp())::bigint");
    let target = (current_time / 60) * 60 - 60;
    let mut tx = pool.begin().await.unwrap();
    PgPaidStorage::check_paid_opening_archive_provenance(&mut tx, book, updated.0)
        .await
        .unwrap();
    PgAuthoring::persist_paid_opening_slot(&mut tx, book, 1, target, 1)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let claim = PgAuthoring::new(pool.clone())
        .claim_paid_opening_slot_at(current_time)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claim.book_id, book);
    let mut tx = pool.begin().await.unwrap();
    let reserved = PgPaidStorage::reserve_paid_opening_free_version(&mut tx, &claim, updated.0)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    publisher
        .stage_paid_opening_single_text(&claim, updated.0, reserved, TEXT_V2)
        .await
        .unwrap();
    assert!(matches!(
        publisher
            .promote_paid_opening_single(&claim, updated.0, reserved)
            .await,
        Err(tor_books::services::authoring::AuthorError::Conflict)
    ));
    pg(&url, &format!(
        "SET lock_timeout='5s';
         INSERT INTO book_paid_opening_execution_caps(book_id,policy_revision,enabled,remaining_openings)
         VALUES({book},1,true,1)"
    ));
    assert_eq!(
        publisher
            .promote_bound_paid_opening_single(&claim, updated.0, reserved)
            .await,
        Err(tor_books::services::authoring::AuthorError::Conflict)
    );
    // The test-only cap constraint forces failure at the debit statement,
    // after the writer reached the pointer and immutable-receipt inserts.
    opening_test_constraint(Some(book));
    let rolled_back = publisher
        .promote_paid_opening_single(&claim, updated.0, reserved)
        .await;
    opening_test_constraint(None);
    assert_eq!(
        rolled_back,
        Err(tor_books::services::authoring::AuthorError::Unavailable)
    );
    let version = updated.0.version_id.get();
    let free = reserved.get();
    let state = pg(
        &url,
        &format!(
            "SELECT c.access_level,c.price_amount,p.version_id,cap.remaining_openings,
                    s.verified_chapters,s.closed_at IS NULL,
                    (SELECT count(*) FROM chapter_versions WHERE id={free}),
                    (SELECT count(*) FROM free_chapter_storage_objects WHERE version_id={free}),
                    (SELECT count(*) FROM book_paid_opening_transition_receipts WHERE free_version_id={free}),
                    (SELECT count(*) FROM outbox_events WHERE aggregate_kind='chapter' AND aggregate_id={chapter}
                       AND payload->>'version_id'='{free}')
             FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id
             JOIN book_paid_opening_execution_caps cap ON cap.book_id=c.book_id
             JOIN book_paid_free_opening_slots s ON s.book_id=cap.book_id AND s.policy_revision=cap.policy_revision
             WHERE c.id={chapter}",
        ),
    );
    assert_eq!(state, format!("paid|175|{version}|1|0|t|0|0|0|0"));
    writeln!(
        std::io::stdout().lock(),
        "ENOT_OPENING_ROLLS_BACK_POINTER_RECEIPT_BYTES_METADATA_AND_CAP_OK"
    )
    .unwrap();

    // Capture the real paid confirmation before the opening. The second
    // actor has sufficient funds but has not acquired any edition.
    let offer = purchase_offer(&app, chapter, (&outsider, &csrf)).await;
    assert!(offer.contains(&format!(
        "expected_version_id={}",
        updated.0.version_id.get()
    )));
    let original_money = money_snapshot(&url, buyer);
    let outsider_money = money_snapshot(&url, outsider_id);
    assert_eq!(outsider_money, "600|0|0|0");

    // Two workers retry the same exact claim concurrently. One commit and
    // one exact replay must return the same reserved FREE identity.
    let (first, second) = tokio::join!(
        publisher.promote_paid_opening_single(&claim, updated.0, reserved),
        publisher.promote_paid_opening_single(&claim, updated.0, reserved),
    );
    assert_eq!(first.unwrap(), reserved.get());
    assert_eq!(second.unwrap(), reserved.get());
    assert_eq!(
        publisher
            .promote_paid_opening_single(&claim, updated.0, reserved)
            .await
            .unwrap(),
        reserved.get()
    );

    // An unbound kernel receipt is not a successful configured replay.
    assert_eq!(
        publisher
            .promote_bound_paid_opening_single(&claim, updated.0, reserved)
            .await,
        Err(tor_books::services::authoring::AuthorError::Conflict)
    );

    // Check both the native HTTP confirmation and the authoritative D
    // repository, not just the earlier UI readiness gate.
    let rejected = post_purchase_offer(&app, chapter, (&outsider, &csrf), &offer).await;
    assert_eq!(rejected.status(), StatusCode::CONFLICT);
    let key = offer
        .split('&')
        .find_map(|part| part.strip_prefix("command_key="))
        .unwrap();
    let command = PurchaseCommand::new(
        PositiveId::new(outsider_id).unwrap(),
        WalletId::new(outsider_id).unwrap(),
        updated.0,
        MoneyMinor::new(175).unwrap(),
        IdempotencyKey::parse(key).unwrap(),
    )
    .unwrap();
    assert!(matches!(
        PgCheckout::new(pool.clone()).checkout_once(&command).await,
        Err(CheckoutError::Inaccessible)
    ));
    assert_eq!(money_snapshot(&url, outsider_id), outsider_money);
    assert_eq!(money_snapshot(&url, buyer), original_money);
    assert_eq!(
        pg(&url, &format!(
            "SELECT cap.remaining_openings,s.verified_chapters,s.closed_at IS NOT NULL,
                    (SELECT count(*) FROM book_paid_opening_transition_receipts WHERE free_version_id={})
             FROM book_paid_opening_execution_caps cap JOIN book_paid_free_opening_slots s USING(book_id,policy_revision)
             WHERE cap.book_id={book}", reserved.get()
        )),
        "0|1|t|1"
    );
    // The impact check is about historical copies, not the current tariff.
    // The existing purchase below must still decrypt the original text/PNG.
    let authoring = PgAuthoring::new(pool.clone());
    let preview = authoring
        .preview_published_chapter_withdrawal(
            owner,
            &session_token_digest(&owner_session),
            book,
            &[1],
        )
        .await
        .unwrap();
    let [impact] = preview.chapters.as_slice() else {
        panic!("one chapter selected");
    };
    assert_eq!(impact.chapter_id, chapter);
    assert_eq!(impact.published_version_id, reserved.get());
    assert!(impact.has_purchase_history);
    assert_ne!(impact.published_version_id, v1);
    assert_eq!(
        authoring
            .preview_published_chapter_withdrawal(
                owner,
                &session_token_digest(&outsider),
                book,
                &[1],
            )
            .await,
        Err(tor_books::services::authoring::AuthorError::Forbidden)
    );
    assert_eq!(money_snapshot(&url, buyer), original_money);
    assert_eq!(money_snapshot(&url, outsider_id), outsider_money);
    writeln!(
        std::io::stdout().lock(),
        "BOOK_07_PREVIEW_SEES_OLD_PURCHASE_WITH_FREE_CURRENT_OK"
    )
    .unwrap();
    let fresh_session = generate_session_token();
    accounts
        .insert_session(
            buyer,
            &session_token_digest(&fresh_session),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    verify_buyer_and_guest(
        &app,
        &url,
        (book, chapter, v1, purchase, reserved.get()),
        (&fresh_session, &outsider, &csrf),
    )
    .await;
    writeln!(
        std::io::stdout().lock(),
        "ENOT_OPENING_PRESERVES_PURCHASED_V1_TEXT_AND_PNG_WHILE_GUEST_GETS_V3_OK"
    )
    .unwrap();
    drop_u_tariff_scheduled::verify(&url, (owner, &owner_session), (&paid_store, &kek)).await;
    verify_multiple_openings(
        &url,
        (&accounts, owner),
        (&registry, &paid_store, &kek),
        &publisher,
    )
    .await;
    opening_trusted_source::verify_exact_source(
        &url,
        (owner, outsider_id, &owner_session),
        (&paid_store, &kek),
        &publisher,
    )
    .await;
    opening_two_configured::verify_two(
        &url,
        (owner, &owner_session),
        (&paid_store, &kek),
        &publisher,
    )
    .await;
    opening_superseded_bound::verify(
        &url,
        (&app, buyer, &fresh_session, &csrf),
        (owner, &owner_session),
        (&paid_store, &kek),
        &publisher,
    )
    .await;
    let (legacy_store, _) = publisher.reader_store();
    drop_u_current_encrypted::verify(
        &url,
        owner,
        (&paid_store, &kek, &legacy_store),
        (&app, &accounts),
    )
    .await;
    Box::pin(drop_u_encrypted_assets::verify(
        &url,
        (owner, &owner_session),
        (&registry, &paid_store, &kek),
        &app,
    ))
    .await;
    opening_checkout_race::verify_orders(
        &url,
        (&accounts, owner),
        (&registry, &paid_store, &kek),
        &publisher,
    )
    .await;
}

async fn verify_multiple_openings(
    url: &str,
    (accounts, owner): (&PgAccounts, i64),
    storage: (&PgStorageRegistry, &S3PrivateStore, &ContentKek),
    publisher: &PgFreeAuthorPublisher<S3FreeChapterStore>,
) {
    let pool = accounts.pool();
    let books = PgPaidStorage::new(pool.clone());
    let scheduler = PgAuthoring::new(pool.clone());
    for cap in [2, 1] {
        let book = scalar(
            url,
            &format!(
                "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
                 VALUES('ci:opening-two-{cap}','ru','Two openings','public',{owner},'basic') RETURNING id"
            ),
        );
        let mut editions = Vec::new();
        for number in [1, 2] {
            let chapter = scalar(
                url,
                &format!(
                    "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
                     VALUES({book},{number},'Two openings','public','paid',175) RETURNING id"
                ),
            );
            let object_id = format!("a18bf0c4-2026-4050-8354-{:012x}", 0x20 + cap * 2 + number);
            let (edition, object) =
                write_encrypted_edition(storage, url, (chapter, 1, TEXT_V2, &object_id)).await;
            books
                .attach_verified_and_publish(
                    owner,
                    book,
                    edition,
                    &object,
                    PaidPublication::Publish {
                        expected_current: None,
                    },
                )
                .await
                .unwrap();
            editions.push(edition);
        }
        let now = scalar(
            url,
            "SELECT floor(extract(epoch FROM clock_timestamp()))::bigint",
        );
        let target = now / 60 * 60 - 60;
        let mut tx = pool.begin().await.unwrap();
        PgPaidStorage::check_paid_opening_archive_provenance(&mut tx, book, editions[0])
            .await
            .unwrap();
        PgAuthoring::persist_paid_opening_slot(&mut tx, book, 1, target, 2)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        pg(
            url,
            &format!(
                "INSERT INTO book_paid_opening_execution_caps(book_id,policy_revision,enabled,remaining_openings)
                 VALUES({book},1,true,{cap})"
            ),
        );
        let claim = scheduler
            .claim_paid_opening_slot_at(now)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(claim.book_id, book);
        assert_eq!(claim.planned_chapters, 2);
        let mut reserved = Vec::new();
        for edition in &editions {
            let mut tx = pool.begin().await.unwrap();
            let version =
                PgPaidStorage::reserve_paid_opening_free_version(&mut tx, &claim, *edition)
                    .await
                    .unwrap();
            tx.commit().await.unwrap();
            publisher
                .stage_paid_opening_single_text(&claim, *edition, version, TEXT_V2)
                .await
                .unwrap();
            reserved.push(version);
        }
        assert_ne!(reserved[0], reserved[1]);
        // The worker has no reply for its first commit, but it does retain the
        // exact original command, so replay can discover the committed ID.
        publisher
            .promote_paid_opening_single(&claim, editions[0], reserved[0])
            .await
            .unwrap();
        assert_eq!(
            publisher
                .promote_paid_opening_single(&claim, editions[0], reserved[0])
                .await
                .unwrap(),
            reserved[0].get()
        );
        assert!(matches!(
            publisher
                .promote_paid_opening_single(&claim, editions[1], reserved[1])
                .await,
            Err(tor_books::services::authoring::AuthorError::Conflict)
        ));
        let resumed = scheduler.resume_paid_opening_claim(&claim).await.unwrap();
        if cap == 2 {
            let resumed = resumed.expect("another chapter fits the same live epoch");
            assert_eq!(resumed.claim_epoch, claim.claim_epoch);
            assert_eq!(resumed.target_unix, target);
            assert_eq!(resumed.verified_chapters, 1);
            assert_eq!(
                publisher
                    .promote_paid_opening_single(&resumed, editions[1], reserved[1])
                    .await
                    .unwrap(),
                reserved[1].get()
            );
        } else {
            assert!(resumed.is_none(), "an exhausted book closes immediately");
        }
        let expected_second = if cap == 2 {
            reserved[1].get()
        } else {
            editions[1].version_id.get()
        };
        let chapter_one = editions[0].chapter_id.get();
        let chapter_two = editions[1].chapter_id.get();
        assert_eq!(
            pg(
                url,
                &format!(
                    "SELECT cap.remaining_openings,s.verified_chapters,s.closed_at IS NOT NULL,
                       (SELECT count(*) FROM book_paid_opening_transition_receipts
                        WHERE chapter_id IN ({chapter_one},{chapter_two})),
                       (SELECT version_id FROM chapter_publications WHERE chapter_id={chapter_one}),
                       (SELECT version_id FROM chapter_publications WHERE chapter_id={chapter_two})
                     FROM book_paid_opening_execution_caps cap
                     JOIN book_paid_free_opening_slots s USING(book_id,policy_revision)
                     WHERE cap.book_id={book}"
                ),
            ),
            format!("0|{cap}|t|{cap}|{}|{expected_second}", reserved[0].get())
        );
    }
    writeln!(
        std::io::stdout().lock(),
        "ENOT_OPENING_TWO_REAL_CHAPTERS_SAME_EPOCH_AND_CAP_ONE_EARLY_CLOSE_OK"
    )
    .unwrap();
}

fn opening_test_constraint(book: Option<i64>) {
    // Migrations own the test tables. This reversible fault injection must
    // never run against an operator connection, even with an explicit URL.
    assert_eq!(env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    let migrator = env::var("MIGRATOR_URL").expect("disposable CI migrator");
    assert!(
        migrator.starts_with("postgresql://tor_migrator:")
            && migrator.ends_with("@127.0.0.1:5432/tor_ci")
    );
    let ddl = match book {
        Some(id) => format!(
            "ALTER TABLE book_paid_opening_execution_caps ADD CONSTRAINT enot_ci_reject_cap_zero
             CHECK (book_id<>{id} OR remaining_openings<>0) NOT VALID"
        ),
        None => concat!(
            "ALTER TABLE book_paid_opening_execution_caps ",
            "DROP CONSTRAINT enot_ci_reject_cap_zero"
        )
        .to_owned(),
    };
    let output = Command::new("psql")
        .args(["-X", "-q", "-v", "ON_ERROR_STOP=1", "--dbname", &migrator])
        .arg("--command")
        .arg(format!("SET lock_timeout='5s'; {ddl}"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "isolated cap fault injection failed"
    );
}

async fn write_encrypted_edition(
    storage: (&PgStorageRegistry, &S3PrivateStore, &ContentKek),
    url: &str,
    edition: (i64, i32, &str, &str),
) -> (ChapterVersionRef, ObjectId) {
    let (registry, store, kek) = storage;
    let (chapter, number, markdown, id) = edition;
    let body = markdown.replace('\'', "''");
    let version = scalar(
        url,
        &format!(
            "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
             VALUES({chapter},{number},'{body}') RETURNING id"
        ),
    );
    let pinned = ChapterVersionRef {
        chapter_id: PositiveId::new(chapter).unwrap(),
        version_id: PositiveId::new(version).unwrap(),
    };
    let id = ObjectId::parse(id).unwrap();
    let sealed = seal_chapter(pinned, id.clone(), markdown, kek).unwrap();
    let object = registry.reserve_pending(&sealed, kek, STORE).await.unwrap();
    let receipt = upload_and_verify(store, &object, &sealed.ciphertext)
        .await
        .unwrap();
    registry.mark_ready(&receipt).await.unwrap();
    (pinned, id)
}

async fn buy_v1(
    app: &Router,
    url: &str,
    ids: (i64, i64, i64),
    (session, csrf): (&str, &str),
) -> i64 {
    let (chapter, buyer, v1) = ids;
    let data = purchase_offer(app, chapter, (session, csrf)).await;
    assert!(data.contains(&format!("expected_version_id={v1}")));
    let result = post_purchase_offer(app, chapter, (session, csrf), &data).await;
    assert_eq!(result.status(), StatusCode::SEE_OTHER);
    scalar(url, &format!(
        "SELECT id FROM chapter_purchase_facts WHERE chapter_id={chapter} AND user_id={buyer} AND version_id={v1}"
    ))
}

async fn purchase_offer(app: &Router, chapter: i64, (session, csrf): (&str, &str)) -> String {
    let route = format!("/me/chapters/{chapter}/buy");
    let cookie = format!("tor-dev-session={session}; tor-dev-csrf={csrf}");
    let form = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(&route)
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(form.status(), StatusCode::OK);
    let html = html_body(form).await;
    let field = |name| {
        let marker = format!("name=\"{name}\" value=\"");
        html.split_once(&marker)
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap()
    };
    assert_eq!(field("expected_price_minor"), "175");
    format!(
        "csrf_token={}&command_key={}&expected_version_id={}&expected_price_minor={}",
        field("csrf_token"),
        field("command_key"),
        field("expected_version_id"),
        field("expected_price_minor"),
    )
}

async fn post_purchase_offer(
    app: &Router,
    chapter: i64,
    (session, csrf): (&str, &str),
    data: &str,
) -> Response {
    app.clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/me/chapters/{chapter}/buy"))
                .header(
                    header::COOKIE,
                    format!("tor-dev-session={session}; tor-dev-csrf={csrf}"),
                )
                .header(header::ORIGIN, ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(data.to_owned()))
                .unwrap(),
        )
        .await
        .unwrap()
}

fn money_snapshot(url: &str, actor: i64) -> String {
    pg(
        url,
        &format!(
            "SELECT balance_minor,
               (SELECT count(*) FROM chapter_purchase_facts WHERE user_id={actor}),
               (SELECT count(*) FROM reader_wallet_entries WHERE user_id={actor}),
               (SELECT count(*) FROM chapter_purchase_commands WHERE user_id={actor})
             FROM reader_wallet_accounts WHERE user_id={actor}"
        ),
    )
}

async fn verify_buyer_and_guest(
    app: &Router,
    url: &str,
    ids: (i64, i64, i64, i64, i64),
    (session, outsider, csrf): (&str, &str, &str),
) {
    let (book, chapter, v1, purchase, v3) = ids;
    let list = private_get(app, "/me/purchases", Some(session)).await;
    assert_eq!(list.status(), StatusCode::OK);
    assert!(html_body(list)
        .await
        .contains(&format!("/read/paid/{chapter}?purchase_id={purchase}")));
    let payload = json!({"purchase_id": purchase.to_string()}).to_string();
    let text_grant = post_grant(app, chapter, Some(session), Some(csrf), ORIGIN, &payload).await;
    assert_eq!(text_grant.status(), StatusCode::OK);
    let text_grant = decode(text_grant).await;
    let image_grant = post_image(app, chapter, session, csrf, &payload).await;
    assert_eq!(image_grant.status(), StatusCode::OK);
    let image_grant = decode(image_grant).await;
    assert_eq!(text_grant["version_id"], v1.to_string());
    assert_eq!(image_grant["version_id"], v1.to_string());
    verify_signed_plaintext([text_grant, image_grant]);
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/v1/chapters/{chapter}/free-grant?format=source"
                ))
                .header(header::ORIGIN, ORIGIN)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()["x-tor-free-version-id"]
            .to_str()
            .unwrap(),
        v3.to_string()
    );
    assert_eq!(
        to_bytes(response.into_body(), 8192).await.unwrap(),
        TEXT_V2.as_bytes()
    );
    assert_denied(app, chapter, outsider, csrf, &payload).await;
    pg(
        url,
        &format!("UPDATE books SET admin_hold=true WHERE id={book}"),
    );
    assert_denied(app, chapter, session, csrf, &payload).await;
    pg(
        url,
        &format!(
            "UPDATE books SET admin_hold=false WHERE id={book};
         INSERT INTO chapter_purchase_revocations(purchase_id,reversal_reference,reason)
         VALUES({purchase},'ci:opening-history-refund','refund')"
        ),
    );
    assert_denied(app, chapter, session, csrf, &payload).await;
}

async fn assert_denied(app: &Router, chapter: i64, session: &str, csrf: &str, data: &str) {
    let body = post_grant(app, chapter, Some(session), Some(csrf), ORIGIN, data).await;
    let image = post_image(app, chapter, session, csrf, data).await;
    for response in [body, image] {
        assert!(matches!(
            response.status(),
            StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
        ));
        assert!(to_bytes(response.into_body(), 8192)
            .await
            .unwrap()
            .is_empty());
    }
}

async fn post_image(app: &Router, chapter: i64, session: &str, csrf: &str, data: &str) -> Response {
    app.clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/reader/chapters/{chapter}/assets/{IMAGE}/delivery-grants"
                ))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ORIGIN, ORIGIN)
                .header("x-csrf-token", csrf)
                .header(
                    header::COOKIE,
                    format!("tor-dev-session={session}; tor-dev-csrf={csrf}"),
                )
                .body(Body::from(data.to_owned()))
                .unwrap(),
        )
        .await
        .unwrap()
}

fn verify_signed_plaintext(grants: [Value; 2]) {
    #[derive(serde::Serialize)]
    struct Input {
        grants: [Value; 2],
        text: &'static str,
        png: &'static str,
    }
    const VERIFY: &str = r#"
const {readFileSync}=require('node:fs');
const {webcrypto,createHash}=require('node:crypto');
const {gunzipSync}=require('node:zlib');
const norm=x=>Buffer.from(x,'base64url');
(async()=>{
  const {grants,text,png}=JSON.parse(readFileSync(0,'utf8'));
  const actual=[];
  for(const {content:c} of grants){
    if(new URL(c.ciphertext_url).origin!=='http://127.0.0.1:9000') throw 0;
    const r=await fetch(c.ciphertext_url);
    if(!r.ok) throw 0;
    const bytes=Buffer.from(await r.arrayBuffer());
    if(createHash('sha256').update(bytes).digest('hex')!==c.object_sha256) throw 0;
    const k=await webcrypto.subtle.importKey('raw',norm(c.dek_b64u),'AES-GCM',false,['decrypt']);
    const clear=Buffer.from(await webcrypto.subtle.decrypt(
      {name:'AES-GCM',iv:norm(c.nonce_b64u),additionalData:norm(c.aad_b64u)},k,bytes));
    actual.push(c.codec==='gzip'?gunzipSync(clear):clear);
  }
  if(!actual[0].equals(Buffer.from(text)) || !actual[1].equals(Buffer.from(png,'hex'))) throw 0;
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
        serde_json::to_writer(
            &mut input,
            &Input {
                grants,
                text: TEXT_V1,
                png: PNG,
            },
        )
        .unwrap();
    }
    assert!(
        child.wait().unwrap().success(),
        "exact signed text and PNG must decrypt"
    );
}
