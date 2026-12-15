//! Distinguish true exhaustion, reclosed receipts and a blocked draft.
use super::*;
use tor_web::paid_author_publish::{run_verified_scheduled_tariff_step, ScheduledTariffStep};

async fn book<'a>(
    url: &'a str,
    owner: i64,
    (store, kek): (&S3PrivateStore, &Arc<ContentKek>),
    label: &str,
) -> Fixture<'a> {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let book = scalar(
        url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:drop-u-slot-edge-{label}','ru','Scheduled slot edge','public',{owner},'basic') RETURNING id"
        ),
    );
    let reads = Arc::new(AtomicUsize::new(0));
    let failed_reads = Arc::new(AtomicUsize::new(0));
    Fixture {
        url,
        book,
        owner,
        books: PgPaidStorage::new(catalog.pool()),
        source: source(&catalog, store, kek, false, reads.clone()),
        failed: source(&catalog, store, kek, true, failed_reads.clone()),
        catalog,
        reads,
        failed_reads,
    }
}

async fn step(fixture: &Fixture<'_>, claim: &PaidOpeningSlotClaim) -> ScheduledTariffStep {
    run_verified_scheduled_tariff_step(&fixture.books, &fixture.source, claim)
        .await
        .unwrap()
}

async fn empty(url: &str, actor: (i64, &str), storage: (&S3PrivateStore, &Arc<ContentKek>)) {
    let fixture = book(url, actor.0, storage, "empty").await;
    let claim = prepare_book(url, &fixture.catalog, fixture.book, actor.1, 2).await;
    assert_eq!(fixture.counters(), "2|0|f|0|0|0");
    assert_eq!(
        step(&fixture, &claim).await,
        ScheduledTariffStep::ClosedEmpty
    );
    assert_eq!(fixture.counters(), "2|0|t|0|0|0");
    assert_eq!(
        step(&fixture, &claim).await,
        ScheduledTariffStep::NoLiveClaim
    );
    assert_eq!(fixture.reads.load(Ordering::SeqCst), 0);
}

async fn manual(fixture: &Fixture<'_>, expected: &TariffCandidate, new_price: i64) {
    switch_verified_manual_tariff(
        &fixture.books,
        &fixture.source,
        ManualTariffChange {
            actor: fixture.owner,
            book: fixture.book,
            expected,
            new_price,
            command_key: &generate_session_token(),
        },
    )
    .await
    .unwrap();
}

async fn reclosed(url: &str, actor: (i64, &str), storage: (&S3PrivateStore, &Arc<ContentKek>)) {
    let fixture = book(url, actor.0, storage, "reclosed").await;
    let first = publish(&fixture, storage.0, storage.1, 1).await;
    let claim = prepare_book(url, &fixture.catalog, fixture.book, actor.1, 2).await;
    assert!(matches!(
        step(&fixture, &claim).await,
        ScheduledTariffStep::Opened { pinned, .. } if pinned == first.pinned
    ));
    fixture.assert_opened(&first).await;
    assert_eq!(fixture.counters(), "1|1|f|1|0|1");
    let free = fixture.candidate(first.pinned).await;
    manual(&fixture, &free, first.price_amount).await;
    let paid = fixture.candidate(first.pinned).await;
    let mut expected = first.clone();
    expected.chapter_revision += 2;
    assert_eq!(paid, expected);
    assert_eq!(fixture.counters(), "1|1|f|2|0|1");
    assert_eq!(
        step(&fixture, &claim).await,
        ScheduledTariffStep::AlreadyOpenedOnly
    );
    assert_eq!(fixture.reads.load(Ordering::SeqCst), 2);
    assert_eq!(fixture.counters(), "1|1|f|2|0|1");
    manual(&fixture, &paid, 0).await;
    fixture.assert_opened(&paid).await;
    assert_eq!(
        step(&fixture, &claim).await,
        ScheduledTariffStep::ClosedEmpty
    );
    assert_eq!(fixture.counters(), "1|1|t|3|0|1");
    assert_eq!(
        step(&fixture, &claim).await,
        ScheduledTariffStep::NoLiveClaim
    );
    assert_eq!(fixture.reads.load(Ordering::SeqCst), 3);
}

async fn working_draft(
    url: &str,
    actor: (i64, &str),
    storage: (&S3PrivateStore, &Arc<ContentKek>),
) {
    let fixture = book(url, actor.0, storage, "draft").await;
    let first = publish(&fixture, storage.0, storage.1, 1).await;
    let second = publish(&fixture, storage.0, storage.1, 2).await;
    let claim = prepare_book(url, &fixture.catalog, fixture.book, actor.1, 2).await;
    let chapter = first.pinned.chapter_id.get();
    let draft = save_chapter(SaveChapterRequest {
        book_id: fixture.book as u64,
        chapter_id: Some(chapter as u64),
        number: 1,
        expected_revision: first.chapter_revision,
        title: "Same edition scheduled opening",
        body: "Prepared unpublished bodyless draft",
        access: "paid",
        price_amount: first.price_amount,
        command_key: &generate_session_token(),
    })
    .unwrap();
    let prepared = fixture
        .books
        .prepare_published_paid_edit_bodyless(actor.0, &draft)
        .await
        .unwrap();
    assert!(!prepared.published);
    assert_eq!(prepared.previous_version_id, first.pinned.version_id.get());
    pg(
        url,
        &format!(
            "INSERT INTO chapter_working_drafts(chapter_id,version_id)
             VALUES({chapter},{})",
            prepared.version_id
        ),
    );
    assert_eq!(
        step(&fixture, &claim).await,
        ScheduledTariffStep::Blocked {
            chapter_id: first.pinned.chapter_id,
        }
    );
    assert_eq!(fixture.counters(), "2|0|f|0|0|3");
    assert_eq!(fixture.reads.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.candidate(second.pinned).await, second);
    pg(
        url,
        &format!("DELETE FROM chapter_working_drafts WHERE chapter_id={chapter}"),
    );
    assert_eq!(fixture.candidate(first.pinned).await, first);
    assert!(matches!(
        step(&fixture, &claim).await,
        ScheduledTariffStep::Opened { pinned, .. } if pinned == first.pinned
    ));
    assert!(matches!(
        step(&fixture, &claim).await,
        ScheduledTariffStep::Opened { pinned, .. } if pinned == second.pinned
    ));
    fixture.assert_opened(&first).await;
    fixture.assert_opened(&second).await;
    assert_eq!(fixture.counters(), "0|2|t|2|0|3");
    assert_eq!(fixture.reads.load(Ordering::SeqCst), 2);
}

pub(super) async fn verify(
    url: &str,
    actor: (i64, &str),
    storage: (&S3PrivateStore, &Arc<ContentKek>),
) {
    empty(url, actor, storage).await;
    reclosed(url, actor, storage).await;
    working_draft(url, actor, storage).await;
    println!("DROP_U_TARIFF_SCHEDULED_SLOT_EDGES_OK");
}
