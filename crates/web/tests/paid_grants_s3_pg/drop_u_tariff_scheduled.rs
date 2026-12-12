//! Real bound occurrence, two atomic openings each in SINGLE and selected PACK.
//! No scheduler timer or automatic chapter selection is enabled.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use tor_books::{
    repositories::{
        paid_storage::{ScheduledTariffOpening, TariffCandidate},
        postgres::{PaidOpeningCadence, PaidOpeningWrite},
    },
    services::authoring::{save_chapter, AuthorError, SaveChapterRequest},
};
use tor_contracts::paid_delivery::{ChapterVersionPort, ObjectRef, SecretValue};
use tor_storage::{
    domain::provider::StorageError,
    repositories::{
        encrypted_pack_catalog::PgEncryptedPackCatalog, encrypted_pack_s3::S3EncryptedPackStore,
        paid_delivery::PgSelectedChapterSource,
    },
    services::encrypted_pack::{
        prepare_encrypted_pack, EncryptedPackFrame, EncryptedPackFrameStore, EncryptedPackMember,
    },
};
use tor_web::{paid_author_publish::open_verified_scheduled_tariff, PgPaidAuthorPublisher};

struct NoRange;

#[async_trait::async_trait]
impl EncryptedPackFrameStore for NoRange {
    async fn fetch_encrypted_frame(&self, _: &EncryptedPackFrame) -> Result<Vec<u8>, StorageError> {
        panic!("explicit SINGLE may not fetch PACK")
    }
}

struct CountingRange {
    inner: S3EncryptedPackStore,
    reads: Arc<AtomicUsize>,
    unavailable: bool,
}

#[async_trait::async_trait]
impl EncryptedPackFrameStore for CountingRange {
    async fn fetch_encrypted_frame(
        &self,
        frame: &EncryptedPackFrame,
    ) -> Result<Vec<u8>, StorageError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        if self.unavailable {
            Err(StorageError::Unavailable)
        } else {
            self.inner.fetch_frame(frame).await
        }
    }
}

struct ReadOnlyStore {
    inner: S3PrivateStore,
    reads: Arc<AtomicUsize>,
    unavailable: bool,
    packed: bool,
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
        assert!(!self.packed, "selected PACK may not fall back to SINGLE");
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
    packs: Option<&S3EncryptedPackStore>,
) -> PgSelectedChapterSource<ReadOnlyStore> {
    let range: Arc<dyn EncryptedPackFrameStore> = match packs {
        Some(inner) => Arc::new(CountingRange {
            inner: inner.clone(),
            reads: reads.clone(),
            unavailable,
        }),
        None => Arc::new(NoRange),
    };
    PgSelectedChapterSource::new(
        Arc::new(
            PgPrivateDelivery::new(
                catalog.pool(),
                ReadOnlyStore {
                    inner: store.clone(),
                    reads,
                    unavailable,
                    packed: packs.is_some(),
                },
                kek.clone(),
                STORE.to_owned(),
            )
            .unwrap(),
        ),
        range,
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

async fn prepare(
    fixture: &Fixture<'_>,
    session: &str,
) -> tor_books::repositories::postgres::PaidOpeningSlotClaim {
    let now = scalar(
        fixture.url,
        "SELECT floor(extract(epoch FROM clock_timestamp()))::bigint",
    );
    let target = now / 60 * 60 - 60;
    let cadence = PaidOpeningCadence {
        enabled: true,
        chapters_per_slot: 2,
        interval_days: 1,
        moscow_minute: i32::try_from((target / 60 + 180).rem_euclid(1440)).unwrap(),
        configured_cap: 2,
    };
    let schedule = PgAuthoring::new(fixture.catalog.pool());
    let digest = session_token_digest(session);
    schedule
        .save_paid_opening_book_settings(
            &digest,
            fixture.book,
            (1, 0),
            PaidOpeningWrite::Override(cadence),
        )
        .await
        .unwrap();
    let view = schedule
        .owned_paid_opening_settings(&digest, fixture.book)
        .await
        .unwrap()
        .unwrap();
    let mut tx = fixture.catalog.pool().begin().await.unwrap();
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
        (fixture.book, planned.policy_revision, target)
    );
    assert_eq!(claim.planned_chapters, 2);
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
    (store, kek, client): (&S3PrivateStore, &Arc<ContentKek>, &Client),
) {
    verify_case(url, (owner, session), (store, kek), None).await;
    println!("DROP_U_TARIFF_SCHEDULED_ATOMIC_OK");
    let packs = S3EncryptedPackStore::new(client.clone());
    verify_case(url, (owner, session), (store, kek), Some(&packs)).await;
    println!("DROP_U_TARIFF_SCHEDULED_PACK_OK");
}

async fn verify_case(
    url: &str,
    (owner, session): (i64, &str),
    (store, kek): (&S3PrivateStore, &Arc<ContentKek>),
    packs: Option<&S3EncryptedPackStore>,
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let pool = catalog.pool();
    let placement = if packs.is_some() { "pack" } else { "single" };
    let book = scalar(
        url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:drop-u-scheduled-tariff:{placement}','ru','Scheduled tariff witness','public',{owner},'basic') RETURNING id"
        ),
    );
    let reads = Arc::new(AtomicUsize::new(0));
    let failed_reads = Arc::new(AtomicUsize::new(0));
    let fixture = Fixture {
        url,
        book,
        owner,
        books: PgPaidStorage::new(pool),
        source: source(&catalog, store, kek, false, reads.clone(), packs),
        failed: source(&catalog, store, kek, true, failed_reads.clone(), packs),
        catalog,
        reads,
        failed_reads,
    };
    let mut first = publish(&fixture, store, kek, 1).await;
    let mut second = publish(&fixture, store, kek, 2).await;
    let stale = first.clone();
    if let Some(packs) = packs {
        select_pack(&fixture, store, packs, [&first, &second]).await;
        first = fixture.candidate(first.pinned).await;
        second = fixture.candidate(second.pinned).await;
        assert_eq!(first.placement_generation, 1);
        assert_eq!(second.placement_generation, 1);
        assert!(first.pack_id.is_some());
        assert_eq!(first.pack_id, second.pack_id);
    }
    let claim = prepare(&fixture, session).await;
    if packs.is_some() {
        let old = ScheduledTariffOpening {
            owner: fixture.owner,
            claim: &claim,
            expected: &stale,
        };
        assert_eq!(
            open_verified_scheduled_tariff(&fixture.books, &fixture.source, old).await,
            Err(AuthorError::Conflict)
        );
        assert_eq!(fixture.reads.load(Ordering::SeqCst), 0);
        assert_eq!(fixture.counters(), "2|0|f|0|0|2");
    }
    verify_occurrence(&fixture, &claim, &first, &second).await;
}

async fn select_pack(
    fixture: &Fixture<'_>,
    store: &S3PrivateStore,
    packs: &S3EncryptedPackStore,
    candidates: [&TariffCandidate; 2],
) {
    // All setup I/O occurs before the scheduled writer's counted provider.
    // These are actual canonical ciphertexts, not a synthetic PACK frame.
    let mut members = Vec::new();
    for old in candidates {
        let encrypted = fixture
            .books
            .encrypted_chapter(old.pinned)
            .await
            .unwrap()
            .unwrap();
        let bytes = store.get_verified(&encrypted.object).await.unwrap();
        members.push((
            EncryptedPackMember {
                pinned: old.pinned,
                object: encrypted.object,
            },
            bytes,
        ));
    }
    let pack_id = ObjectId::parse("a18bf0c4-2026-4050-8354-00000000b005").unwrap();
    let prepared = prepare_encrypted_pack(STORE, &pack_id, &members).unwrap();
    let proof = packs.upload_and_verify(&prepared).await.unwrap();
    let placements = PgEncryptedPackCatalog::new(fixture.catalog.pool());
    placements.record_candidate(&proof).await.unwrap();
    for (member, _) in &members {
        assert!(placements
            .compare_and_select(member, STORE, 0, Some(&pack_id))
            .await
            .unwrap());
    }
}

async fn verify_occurrence(
    fixture: &Fixture<'_>,
    claim: &tor_books::repositories::postgres::PaidOpeningSlotClaim,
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
