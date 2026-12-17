//! Real bound occurrence, verified SINGLE bytes, two atomic openings.
//! No scheduler timer or automatic chapter selection is enabled.
use super::*;

#[path = "drop_u_tariff_scheduled/author_races.rs"]
mod author_races;
#[path = "drop_u_tariff_scheduled/batch.rs"]
mod batch;
#[path = "drop_u_tariff_scheduled/cycle.rs"]
mod cycle;
#[path = "drop_u_tariff_scheduled/edge_cases.rs"]
mod edge_cases;
#[path = "drop_u_tariff_scheduled/fences.rs"]
mod fences;
#[path = "drop_u_tariff_scheduled/recovery.rs"]
mod recovery;
#[path = "drop_u_tariff_scheduled/runtime.rs"]
mod runtime;
#[path = "drop_u_tariff_scheduled/stress.rs"]
mod stress;
#[path = "drop_u_tariff_scheduled/tick.rs"]
mod tick;
#[path = "drop_u_tariff_scheduled/two_pack.rs"]
mod two_pack;

use std::sync::atomic::{AtomicUsize, Ordering};
use tor_books::{
    repositories::{
        paid_storage::{ManualTariffChange, ScheduledTariffOpening, TariffCandidate},
        postgres::{PaidOpeningCadence, PaidOpeningSlotClaim, PaidOpeningWrite},
    },
    services::authoring::{save_chapter, AuthorError, SaveChapterRequest},
};
use tor_contracts::paid_delivery::{ObjectRef, SecretValue};
use tor_storage::{
    domain::provider::StorageError,
    repositories::{
        encrypted_pack_catalog::PgEncryptedPackCatalog, encrypted_pack_s3::S3EncryptedPackStore,
        paid_delivery::PgSelectedChapterSource,
    },
    services::encrypted_pack::{EncryptedPackFrame, EncryptedPackFrameStore, EncryptedPackMember},
};
use tor_web::{
    paid_author_publish::{open_verified_scheduled_tariff, switch_verified_manual_tariff},
    PgPaidAuthorPublisher,
};

struct NoRange;

#[async_trait::async_trait]
impl EncryptedPackFrameStore for NoRange {
    async fn fetch_encrypted_frame(&self, _: &EncryptedPackFrame) -> Result<Vec<u8>, StorageError> {
        panic!("explicit SINGLE may not fetch PACK")
    }
}

struct ReadOnlyStore {
    inner: S3PrivateStore,
    reads: Arc<AtomicUsize>,
    unavailable: bool,
}

#[async_trait::async_trait]
impl PrivateObjectStore for ReadOnlyStore {
    async fn put_immutable(&self, _: &ObjectRef, _: &[u8]) -> Result<(), StorageError> {
        panic!("scheduled tariff opening must not PUT")
    }

    async fn head_verified(&self, _: &ObjectRef) -> Result<bool, StorageError> {
        panic!("actual bytes required")
    }

    async fn get_verified(&self, object: &ObjectRef) -> Result<Vec<u8>, StorageError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        if self.unavailable {
            Err(StorageError::Unavailable)
        } else {
            self.inner.get_verified(object).await
        }
    }

    async fn presign_verified(
        &self,
        _: &ObjectRef,
        _: Duration,
    ) -> Result<SecretValue, StorageError> {
        panic!("opening must not sign")
    }
}

struct Fixture<'a> {
    url: &'a str,
    book: i64,
    owner: i64,
    catalog: PgCatalog,
    books: PgPaidStorage,
    source: PgSelectedChapterSource<ReadOnlyStore>,
    failed: PgSelectedChapterSource<ReadOnlyStore>,
    reads: Arc<AtomicUsize>,
    failed_reads: Arc<AtomicUsize>,
}

fn source(
    catalog: &PgCatalog,
    store: &S3PrivateStore,
    kek: &Arc<ContentKek>,
    unavailable: bool,
    reads: Arc<AtomicUsize>,
) -> PgSelectedChapterSource<ReadOnlyStore> {
    PgSelectedChapterSource::new(
        Arc::new(
            PgPrivateDelivery::new(
                catalog.pool(),
                ReadOnlyStore {
                    inner: store.clone(),
                    reads,
                    unavailable,
                },
                kek.clone(),
                STORE.to_owned(),
            )
            .unwrap(),
        ),
        Arc::new(NoRange),
    )
}

impl Fixture<'_> {
    fn counters(&self) -> String {
        let book = self.book;
        pg(
            self.url,
            &format!(
                "SELECT cap.remaining_openings,s.verified_chapters,s.closed_at IS NOT NULL,
                   (SELECT count(*) FROM chapter_tariff_transition_receipts WHERE book_id={book}),
                   (SELECT count(*) FROM book_paid_opening_preparations WHERE book_id={book}),
                   (SELECT count(*) FROM chapter_versions v JOIN chapters c ON c.id=v.chapter_id
                    WHERE c.book_id={book})
                 FROM book_paid_opening_execution_caps cap
                 JOIN book_paid_free_opening_slots s USING(book_id,policy_revision)
                 WHERE cap.book_id={book}"
            ),
        )
    }

    async fn candidate(&self, pinned: ChapterVersionRef) -> TariffCandidate {
        self.books
            .inspect_owned_tariff_candidate(self.owner, self.book, pinned)
            .await
            .unwrap()
            .unwrap()
    }

    async fn assert_opened(&self, old: &TariffCandidate) {
        let mut expected = old.clone();
        expected.price_amount = 0;
        expected.chapter_revision += 1;
        assert_eq!(self.candidate(old.pinned).await, expected);
    }
}

pub(super) async fn prepare_book(
    url: &str,
    catalog: &PgCatalog,
    book: i64,
    session: &str,
    count: i32,
) -> PaidOpeningSlotClaim {
    let now = scalar(
        url,
        "SELECT floor(extract(epoch FROM clock_timestamp()))::bigint",
    );
    let target = now / 60 * 60 - 60;
    let cadence = PaidOpeningCadence {
        enabled: true,
        chapters_per_slot: count,
        interval_days: 1,
        moscow_minute: i32::try_from((target / 60 + 180).rem_euclid(1440)).unwrap(),
        configured_cap: count,
    };
    let schedule = PgAuthoring::new(catalog.pool());
    let digest = session_token_digest(session);
    schedule
        .save_paid_opening_book_settings(&digest, book, (1, 0), PaidOpeningWrite::Override(cadence))
        .await
        .unwrap();
    let view = schedule
        .owned_paid_opening_settings(&digest, book)
        .await
        .unwrap()
        .unwrap();
    let mut tx = catalog.pool().begin().await.unwrap();
    let planned = PgAuthoring::prepare_paid_opening_due_slot_at(&mut tx, view, target)
        .await
        .unwrap()
        .unwrap();
    tx.commit().await.unwrap();
    let claim = schedule
        .claim_bound_paid_opening_slot_at(now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (claim.book_id, claim.policy_revision, claim.target_unix),
        (book, planned.policy_revision, target)
    );
    assert_eq!(claim.planned_chapters, count);
    assert_eq!(claim.verified_chapters, 0);
    claim
}

async fn publish(
    fixture: &Fixture<'_>,
    store: &S3PrivateStore,
    kek: &Arc<ContentKek>,
    number: i32,
) -> TariffCandidate {
    let publisher = PgPaidAuthorPublisher::new(
        PgCatalog::connect(fixture.url).await.unwrap(),
        store.clone(),
        Arc::new(ContentKeyring::v1_only(kek.clone())),
        STORE.to_owned(),
    )
    .unwrap();
    let request = save_chapter(SaveChapterRequest {
        book_id: fixture.book as u64,
        chapter_id: None,
        number,
        expected_revision: 0,
        title: "Same edition scheduled opening",
        body: "Exact scheduled encrypted text",
        access: "paid",
        price_amount: 175,
        command_key: &generate_session_token(),
    })
    .unwrap();
    publisher
        .publish_bodyless(fixture.owner, &request)
        .await
        .unwrap();
    let chapter = scalar(
        fixture.url,
        &format!(
            "SELECT id FROM chapters WHERE book_id={} AND chapter_no={number}",
            fixture.book
        ),
    );
    let version = scalar(
        fixture.url,
        &format!("SELECT version_id FROM chapter_publications WHERE chapter_id={chapter}"),
    );
    fixture
        .candidate(ChapterVersionRef {
            chapter_id: PositiveId::new(chapter).unwrap(),
            version_id: PositiveId::new(version).unwrap(),
        })
        .await
}

pub(super) async fn verify(
    url: &str,
    (owner, session): (i64, &str),
    (store, kek): (&S3PrivateStore, &Arc<ContentKek>),
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let pool = catalog.pool();
    let book = scalar(
        url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:drop-u-scheduled-tariff','ru','Scheduled tariff witness','public',{owner},'basic') RETURNING id"
        ),
    );
    let reads = Arc::new(AtomicUsize::new(0));
    let failed_reads = Arc::new(AtomicUsize::new(0));
    let fixture = Fixture {
        url,
        book,
        owner,
        books: PgPaidStorage::new(pool),
        source: source(&catalog, store, kek, false, reads.clone()),
        failed: source(&catalog, store, kek, true, failed_reads.clone()),
        catalog,
        reads,
        failed_reads,
    };
    let first = publish(&fixture, store, kek, 1).await;
    let second = publish(&fixture, store, kek, 2).await;
    let claim = prepare_book(url, &fixture.catalog, book, session, 2).await;
    verify_occurrence(&fixture, &claim, &first, &second).await;
    println!("DROP_U_TARIFF_SCHEDULED_ATOMIC_OK");
    recovery::verify(url, (owner, session), (store, kek)).await;
    fences::verify(url, (owner, session), (store, kek)).await;
    Box::pin(author_races::verify(url, (owner, session), (store, kek))).await;
    Box::pin(edge_cases::verify(url, (owner, session), (store, kek))).await;
    Box::pin(stress::verify(
        url,
        &fixture.books,
        (owner, book),
        (&fixture.source, &fixture.failed),
        first.pinned,
    ))
    .await;
    assert_eq!(fixture.reads.load(Ordering::SeqCst), 2 + stress::SWITCHES);
    assert_eq!(fixture.failed_reads.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.counters(), "0|2|t|502|0|2");
    println!("DROP_U_TARIFF_STRESS_SINGLE_OK");
    Box::pin(tick::verify(url, (owner, session), (store, kek))).await;
    Box::pin(cycle::verify(url, (owner, session), (store, kek))).await;
    Box::pin(batch::verify(url, (owner, session), (store, kek))).await;
    Box::pin(runtime::verify(url, (owner, session), (store, kek))).await;
}

async fn verify_occurrence(
    fixture: &Fixture<'_>,
    claim: &PaidOpeningSlotClaim,
    first: &TariffCandidate,
    second: &TariffCandidate,
) {
    let open = ScheduledTariffOpening {
        owner: fixture.owner,
        claim,
        expected: first,
    };
    assert_eq!(fixture.counters(), "2|0|f|0|0|2");
    let mut stale = claim.clone();
    stale.claim_epoch += 1;
    let stale_open = ScheduledTariffOpening {
        claim: &stale,
        ..open
    };
    assert_eq!(
        open_verified_scheduled_tariff(&fixture.books, &fixture.source, stale_open).await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(fixture.reads.load(Ordering::SeqCst), 0);
    assert_eq!(
        open_verified_scheduled_tariff(&fixture.books, &fixture.failed, open).await,
        Err(AuthorError::Unavailable)
    );
    assert_eq!(fixture.counters(), "2|0|f|0|0|2");
    assert_eq!(fixture.candidate(first.pinned).await, *first);
    let id = open_verified_scheduled_tariff(&fixture.books, &fixture.source, open)
        .await
        .unwrap();
    fixture.assert_opened(first).await;
    assert_eq!(fixture.counters(), "1|1|f|1|0|2");
    assert_eq!(
        open_verified_scheduled_tariff(&fixture.books, &fixture.failed, open)
            .await
            .unwrap(),
        id
    );
    let old_second = ScheduledTariffOpening {
        expected: second,
        ..open
    };
    assert_eq!(
        open_verified_scheduled_tariff(&fixture.books, &fixture.source, old_second).await,
        Err(AuthorError::Conflict)
    );
    let resumed = PgAuthoring::new(fixture.catalog.pool())
        .resume_paid_opening_claim(claim)
        .await
        .unwrap()
        .unwrap();
    let mut tx = fixture.catalog.pool().begin().await.unwrap();
    assert_eq!(
        PgPaidStorage::reserve_bound_paid_opening_free_version(&mut tx, &resumed, second.pinned)
            .await,
        Err(AuthorError::Conflict)
    );
    tx.rollback().await.unwrap();
    let next = ScheduledTariffOpening {
        claim: &resumed,
        expected: second,
        ..open
    };
    let second_id = open_verified_scheduled_tariff(&fixture.books, &fixture.source, next)
        .await
        .unwrap();
    assert_ne!(id, second_id);
    fixture.assert_opened(second).await;
    assert_eq!(fixture.counters(), "0|2|t|2|0|2");
    assert_eq!(
        open_verified_scheduled_tariff(&fixture.books, &fixture.failed, next)
            .await
            .unwrap(),
        second_id
    );
    assert_eq!(fixture.reads.load(Ordering::SeqCst), 2);
    assert_eq!(fixture.failed_reads.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.counters(), "0|2|t|2|0|2");
}

struct CountRange {
    packs: S3EncryptedPackStore,
    reads: Arc<AtomicUsize>,
    unavailable: bool,
}

#[async_trait::async_trait]
impl EncryptedPackFrameStore for CountRange {
    async fn fetch_encrypted_frame(
        &self,
        frame: &EncryptedPackFrame,
    ) -> Result<Vec<u8>, StorageError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        if self.unavailable {
            Err(StorageError::Unavailable)
        } else {
            self.packs.fetch_frame(frame).await
        }
    }
}

fn pack_source(
    catalog: &PgCatalog,
    (store, kek, packs): (&S3PrivateStore, &Arc<ContentKek>, &S3EncryptedPackStore),
    reads: &Arc<AtomicUsize>,
    single_reads: &Arc<AtomicUsize>,
    unavailable: bool,
) -> PgSelectedChapterSource<ReadOnlyStore> {
    PgSelectedChapterSource::new(
        Arc::new(
            PgPrivateDelivery::new(
                catalog.pool(),
                ReadOnlyStore {
                    inner: store.clone(),
                    reads: single_reads.clone(),
                    unavailable: true,
                },
                kek.clone(),
                STORE.to_owned(),
            )
            .unwrap(),
        ),
        Arc::new(CountRange {
            packs: packs.clone(),
            reads: reads.clone(),
            unavailable,
        }),
    )
}

/// Reuse the already uploaded real PACK, without another write or edition.
pub(super) async fn verify_pack(
    url: &str,
    (owner, session): (i64, &str),
    book: i64,
    storage: (&S3PrivateStore, &Arc<ContentKek>, &S3EncryptedPackStore),
    member: &EncryptedPackMember,
    pack: &ObjectId,
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let books = PgPaidStorage::new(catalog.pool());
    let selections = PgEncryptedPackCatalog::new(catalog.pool());
    let old = selections.selection(member, STORE).await.unwrap();
    assert!(old.pack.is_none());
    assert!(selections
        .compare_and_select(member, STORE, old.generation, Some(pack))
        .await
        .unwrap());
    let range = Arc::new(AtomicUsize::new(0));
    let single = Arc::new(AtomicUsize::new(0));
    let good = pack_source(&catalog, storage, &range, &single, false);
    let broken = pack_source(&catalog, storage, &range, &single, true);
    let initial = books
        .inspect_owned_tariff_candidate(owner, book, member.pinned)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(initial.price_amount, 0);
    switch_verified_manual_tariff(
        &books,
        &good,
        ManualTariffChange {
            actor: owner,
            book,
            expected: &initial,
            new_price: 175,
            command_key: &generate_session_token(),
        },
    )
    .await
    .unwrap();
    let paid = books
        .inspect_owned_tariff_candidate(owner, book, member.pinned)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(paid.pack_id.as_ref(), Some(pack));
    let claim = prepare_book(url, &catalog, book, session, 1).await;
    let opening = ScheduledTariffOpening {
        owner,
        claim: &claim,
        expected: &paid,
    };
    assert_eq!(slot_state(url, book), "1|0|f|0");
    assert_eq!(
        open_verified_scheduled_tariff(&books, &broken, opening).await,
        Err(AuthorError::Unavailable)
    );
    assert_eq!(slot_state(url, book), "1|0|f|0");
    assert_eq!(
        books
            .inspect_owned_tariff_candidate(owner, book, member.pinned)
            .await
            .unwrap(),
        Some(paid.clone())
    );
    let id = open_verified_scheduled_tariff(&books, &good, opening)
        .await
        .unwrap();
    assert_eq!(
        open_verified_scheduled_tariff(&books, &broken, opening)
            .await
            .unwrap(),
        id
    );
    assert_eq!(slot_state(url, book), "0|1|t|1");
    assert_eq!(range.load(Ordering::SeqCst), 3);
    assert_eq!(single.load(Ordering::SeqCst), 0);
    let mut expected = paid;
    expected.price_amount = 0;
    expected.chapter_revision += 1;
    assert_eq!(
        books
            .inspect_owned_tariff_candidate(owner, book, member.pinned)
            .await
            .unwrap(),
        Some(expected)
    );
    Box::pin(stress::verify(
        url,
        &books,
        (owner, book),
        (&good, &broken),
        member.pinned,
    ))
    .await;
    assert_eq!(range.load(Ordering::SeqCst), 3 + stress::SWITCHES);
    assert_eq!(single.load(Ordering::SeqCst), 0);
    assert_eq!(slot_state(url, book), "0|1|t|1");
    println!("DROP_U_TARIFF_STRESS_PACK_OK");
    let current = selections.selection(member, STORE).await.unwrap();
    assert_eq!(current.generation, old.generation + 1);
    assert!(selections
        .compare_and_select(member, STORE, current.generation, None)
        .await
        .unwrap());
    println!("DROP_U_TARIFF_SCHEDULED_PACK_OK");
    Box::pin(two_pack::verify(url, (owner, session), storage)).await;
}

pub(super) fn slot_state(url: &str, book: i64) -> String {
    pg(
        url,
        &format!(
            "SELECT cap.remaining_openings,s.verified_chapters,s.closed_at IS NOT NULL,
               (SELECT count(*) FROM chapter_tariff_transition_receipts r
                WHERE r.book_id=cap.book_id AND r.authorization_id=cap.policy_revision)
             FROM book_paid_opening_execution_caps cap
             JOIN book_paid_free_opening_slots s USING(book_id,policy_revision)
             WHERE cap.book_id={book}"
        ),
    )
}
