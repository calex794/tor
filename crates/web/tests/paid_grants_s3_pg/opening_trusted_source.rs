//! Copy only authenticated bodyless PAID bytes into the private future FREE source.
use super::*;
use tor_books::services::authoring::{save_chapter, AuthorError, SaveChapterRequest};
use tor_web::PgPaidAuthorPublisher;

pub(super) async fn verify_exact_source(
    url: &str,
    (owner, foreign): (i64, i64),
    (paid_store, kek): (&S3PrivateStore, &Arc<ContentKek>),
    free: &PgFreeAuthorPublisher<S3FreeChapterStore>,
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let pool = catalog.pool();
    let paid = PgPaidAuthorPublisher::new(
        catalog,
        paid_store.clone(),
        Arc::new(ContentKeyring::v1_only(kek.clone())),
        STORE.to_owned(),
    )
    .unwrap();
    let book = scalar(
        url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:opening-trusted-source','ru','Trusted source','public',{owner},'basic') RETURNING id"
        ),
    );
    let entry = save_chapter(SaveChapterRequest {
        book_id: book as u64,
        chapter_id: None,
        number: 1,
        expected_revision: 0,
        title: "Bodyless opening source",
        body: TEXT_V2,
        access: "paid",
        price_amount: 175,
        command_key: &generate_session_token(),
    })
    .unwrap();
    paid.publish_bodyless(owner, &entry).await.unwrap();
    let chapter = scalar(
        url,
        &format!("SELECT id FROM chapters WHERE book_id={book}"),
    );
    let old = scalar(
        url,
        &format!("SELECT version_id FROM chapter_publications WHERE chapter_id={chapter}"),
    );
    let current = ChapterVersionRef {
        chapter_id: PositiveId::new(chapter).unwrap(),
        version_id: PositiveId::new(old).unwrap(),
    };
    let now = scalar(
        url,
        "SELECT floor(extract(epoch FROM clock_timestamp()))::bigint",
    );
    let mut tx = pool.begin().await.unwrap();
    PgPaidStorage::check_paid_opening_archive_provenance(&mut tx, book, current)
        .await
        .unwrap();
    PgAuthoring::persist_paid_opening_slot(&mut tx, book, 1, now / 60 * 60 - 60, 1)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    pg(
        url,
        &format!(
            "INSERT INTO book_paid_opening_execution_caps(book_id,policy_revision,enabled,remaining_openings)
             VALUES({book},1,true,1)"
        ),
    );
    let claim = PgAuthoring::new(pool.clone())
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
    let next = reserved.get();
    assert_eq!(
        paid.stage_owned_paid_opening_single(free, foreign, &claim, current, reserved)
            .await,
        Err(AuthorError::Missing)
    );
    assert_eq!(
        scalar(
            url,
            &format!(
                "SELECT count(*) FROM book_paid_opening_verified_single_sources
                 WHERE reserved_free_version_id={next}"
            )
        ),
        0
    );
    paid.stage_owned_paid_opening_single(free, owner, &claim, current, reserved)
        .await
        .unwrap();
    let (tx, exact) = free
        .lock_fresh_paid_opening_single_source(&claim, current, reserved)
        .await
        .unwrap();
    assert_eq!(exact.version_id, next);
    assert_eq!(exact.size_bytes, TEXT_V2.len() as u64);
    tx.rollback().await.unwrap();
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT c.access_level,c.price_amount,p.version_id,v.body_markdown IS NULL,
                        cap.remaining_openings,
                        (SELECT count(*) FROM chapter_versions WHERE id={next}),
                        (SELECT count(*) FROM book_paid_opening_transition_receipts
                         WHERE free_version_id={next})
                 FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id
                 JOIN chapter_versions v ON v.id=p.version_id
                 JOIN book_paid_opening_execution_caps cap ON cap.book_id=c.book_id
                 WHERE c.id={chapter}"
            ),
        ),
        format!("paid|175|{old}|t|1|0|0")
    );
    // Finish this synthetic slot so the following independent race fixtures
    // are not picking up work from the source-only contract probe.
    let mut tx = pool.begin().await.unwrap();
    PgPaidStorage::check_paid_opening_archive_provenance(&mut tx, book, current)
        .await
        .unwrap();
    assert!(
        PgAuthoring::invalidate_paid_opening_slot(&mut tx, book, 1, claim.target_unix)
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
    writeln!(
        std::io::stdout().lock(),
        "ENOT_OPENING_VERIFIED_BODYLESS_OWNER_SOURCE_WITH_NO_RELEASE_OK"
    )
    .unwrap();
}
