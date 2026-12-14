//! Exact selected PACK body, two independent encrypted images, one tariff CAS.
use super::super::drop_u_tariff_scheduled::{prepare_book, slot_state};
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use tor_books::{
    repositories::paid_storage::{IllustratedTariffCandidate, ScheduledTariffOpening},
    services::authoring::{save_chapter, AuthorError, SaveChapterRequest},
};
use tor_contracts::paid_delivery::{EncryptedObjectKind, ObjectRef, SecretValue};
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
use tor_web::{
    paid_author_publish::{
        open_verified_scheduled_illustrated_tariff, run_verified_scheduled_tariff_step,
        ScheduledTariffStep,
    },
    PgPaidAuthorPublisher,
};

const PACK_ID: &str = "a18bf0c4-2026-4050-8354-00000000e001";
const BODY_ID: &str = "a18bf0c4-2026-4050-8354-00000000e002";
const FIRST_IMAGE: &str = "a18bf0c4-2026-4050-8354-00000000e003";
const SECOND_IMAGE: &str = "a18bf0c4-2026-4050-8354-00000000e004";
const BODY_TEXT: &str = concat!(
    "Selected illustrated PACK text\n\n",
    "![One](asset:a18bf0c4-2026-4050-8354-00000000e003)\n\n",
    "![Two](asset:a18bf0c4-2026-4050-8354-00000000e004)"
);

type Storage<'a> = (
    &'a PgStorageRegistry,
    &'a S3PrivateStore,
    &'a Arc<ContentKek>,
    &'a S3EncryptedPackStore,
);

enum Effect {
    Normal,
    MissingSecond,
    CorruptSecond,
    ChangePlacement {
        catalog: PgEncryptedPackCatalog,
        member: EncryptedPackMember,
        generation: i64,
    },
    Forbidden,
}

struct Images {
    inner: S3PrivateStore,
    effect: Effect,
    reads: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl PrivateObjectStore for Images {
    async fn put_immutable(&self, _: &ObjectRef, _: &[u8]) -> Result<(), StorageError> {
        panic!("tariff operation must not PUT")
    }

    async fn head_verified(&self, _: &ObjectRef) -> Result<bool, StorageError> {
        panic!("tariff operation requires actual bytes")
    }

    async fn get_verified(&self, object: &ObjectRef) -> Result<Vec<u8>, StorageError> {
        assert!(
            !matches!(self.effect, Effect::Forbidden),
            "replay must not read"
        );
        assert_eq!(
            object.kind,
            EncryptedObjectKind::ChapterAsset,
            "no SINGLE fallback"
        );
        self.reads.fetch_add(1, Ordering::SeqCst);
        if object.object_id.as_str() != SECOND_IMAGE {
            return self.inner.get_verified(object).await;
        }
        if matches!(self.effect, Effect::MissingSecond) {
            return Err(StorageError::Unavailable);
        }
        let mut bytes = self.inner.get_verified(object).await?;
        match &self.effect {
            Effect::CorruptSecond => *bytes.last_mut().unwrap() ^= 1,
            Effect::ChangePlacement {
                catalog,
                member,
                generation,
            } => {
                assert!(catalog
                    .compare_and_select(member, STORE, *generation, None)
                    .await
                    .unwrap());
            }
            _ => {}
        }
        Ok(bytes)
    }

    async fn presign_verified(
        &self,
        _: &ObjectRef,
        _: Duration,
    ) -> Result<SecretValue, StorageError> {
        panic!("tariff operation must not sign")
    }
}

#[derive(Clone, Copy)]
enum RangeMode {
    Normal,
    Missing,
    Forbidden,
}

struct Range {
    inner: S3EncryptedPackStore,
    reads: Arc<AtomicUsize>,
    mode: RangeMode,
}

#[async_trait::async_trait]
impl EncryptedPackFrameStore for Range {
    async fn fetch_encrypted_frame(
        &self,
        frame: &EncryptedPackFrame,
    ) -> Result<Vec<u8>, StorageError> {
        assert_eq!(frame.target().id().as_str(), PACK_ID);
        assert_eq!(frame.member().object.object_id.as_str(), BODY_ID);
        self.reads.fetch_add(1, Ordering::SeqCst);
        match self.mode {
            RangeMode::Normal => self.inner.fetch_frame(frame).await,
            RangeMode::Missing => Err(StorageError::Unavailable),
            RangeMode::Forbidden => panic!("replay must not fetch PACK"),
        }
    }
}

struct Fixture<'a> {
    url: &'a str,
    owner: i64,
    book: i64,
    catalog: PgCatalog,
    books: PgPaidStorage,
    images: Arc<AtomicUsize>,
    ranges: Arc<AtomicUsize>,
}

impl Fixture<'_> {
    fn source(
        &self,
        (_, store, kek, packs): Storage<'_>,
        effect: Effect,
        mode: RangeMode,
    ) -> PgSelectedChapterSource<Images> {
        PgSelectedChapterSource::new(
            Arc::new(
                PgPrivateDelivery::new(
                    self.catalog.pool(),
                    Images {
                        inner: store.clone(),
                        effect,
                        reads: self.images.clone(),
                    },
                    kek.clone(),
                    STORE.to_owned(),
                )
                .unwrap(),
            ),
            Arc::new(Range {
                inner: packs.clone(),
                reads: self.ranges.clone(),
                mode,
            }),
        )
    }

    async fn candidate(&self, pinned: ChapterVersionRef) -> IllustratedTariffCandidate {
        self.books
            .inspect_owned_illustrated_tariff_candidate(self.owner, self.book, pinned)
            .await
            .unwrap()
            .unwrap()
    }

    fn reads(&self) -> (usize, usize) {
        (
            self.ranges.load(Ordering::SeqCst),
            self.images.load(Ordering::SeqCst),
        )
    }
}

#[path = "drop_u_tariff_illustrated_pack/fixture.rs"]
mod fixture;
use fixture::{publish_images, select_pack};

async fn reject_failures(
    fixture: &Fixture<'_>,
    storage: Storage<'_>,
    opening: ScheduledTariffOpening<'_>,
    snapshot: &IllustratedTariffCandidate,
) {
    for (effect, mode) in [
        (Effect::Normal, RangeMode::Missing),
        (Effect::MissingSecond, RangeMode::Normal),
        (Effect::CorruptSecond, RangeMode::Normal),
    ] {
        let source = fixture.source(storage, effect, mode);
        assert_eq!(
            open_verified_scheduled_illustrated_tariff(&fixture.books, &source, opening, snapshot)
                .await,
            Err(AuthorError::Unavailable)
        );
        assert_eq!(slot_state(fixture.url, fixture.book), "1|0|f|0");
        assert_eq!(fixture.candidate(snapshot.body.pinned).await, *snapshot);
    }
    assert_eq!(fixture.reads(), (3, 4));
}

async fn placement_race(
    fixture: &Fixture<'_>,
    storage: Storage<'_>,
    opening: ScheduledTariffOpening<'_>,
    snapshot: &IllustratedTariffCandidate,
    member: &EncryptedPackMember,
) {
    let source = fixture.source(
        storage,
        Effect::ChangePlacement {
            catalog: PgEncryptedPackCatalog::new(fixture.catalog.pool()),
            member: member.clone(),
            generation: snapshot.body.placement_generation,
        },
        RangeMode::Normal,
    );
    assert_eq!(
        open_verified_scheduled_illustrated_tariff(&fixture.books, &source, opening, snapshot)
            .await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(slot_state(fixture.url, fixture.book), "1|0|f|0");
    let single = fixture.candidate(snapshot.body.pinned).await;
    assert_eq!(single.body.pack_id, None);
    assert_eq!(
        single.body.placement_generation,
        snapshot.body.placement_generation + 1
    );
    let mut expected = snapshot.clone();
    expected.body.pack_id = None;
    expected.body.placement_generation += 1;
    assert_eq!(single, expected);
    let catalog = PgEncryptedPackCatalog::new(fixture.catalog.pool());
    let pack = ObjectId::parse(PACK_ID).unwrap();
    assert!(catalog
        .compare_and_select(member, STORE, single.body.placement_generation, Some(&pack))
        .await
        .unwrap());
    let forbidden = fixture.source(storage, Effect::Forbidden, RangeMode::Forbidden);
    assert_eq!(
        open_verified_scheduled_illustrated_tariff(&fixture.books, &forbidden, opening, snapshot)
            .await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(fixture.reads(), (4, 6));
}

fn check_receipt(fixture: &Fixture<'_>, snapshot: &IllustratedTariffCandidate, id: i64) {
    let chapter = snapshot.body.pinned.chapter_id.get();
    let version = snapshot.body.pinned.version_id.get();
    let generation = snapshot.body.placement_generation;
    assert_eq!(
        scalar(
            fixture.url,
            &format!(
                "SELECT count(*) FROM chapter_tariff_transition_receipts
                 WHERE id={id} AND chapter_id={chapter} AND version_id={version}
                   AND object_id='{BODY_ID}' AND pack_id='{PACK_ID}'
                   AND placement_generation={generation}
                   AND asset_snapshot=chapter_tariff_asset_snapshot(chapter_id,version_id)
                   AND jsonb_array_length(asset_snapshot)=2"
            ),
        ),
        1
    );
    assert_eq!(
        pg(
            fixture.url,
            &format!(
                "SELECT count(*),count(*) FILTER(WHERE c.access_level='paid')
                 FROM chapter_versions v JOIN chapters c ON c.id=v.chapter_id
                 WHERE c.book_id={}",
                fixture.book
            ),
        ),
        "2|1"
    );
}

pub(super) async fn verify(
    url: &str,
    (owner, session): (i64, &str),
    storage: Storage<'_>,
    base_app: &Router,
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let book = scalar(
        url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:drop-u-illustrated-pack','ru','Illustrated PACK opening','public',{owner},'basic') RETURNING id"
        ),
    );
    let fixture = Fixture {
        url,
        owner,
        book,
        books: PgPaidStorage::new(catalog.pool()),
        catalog,
        images: Arc::new(AtomicUsize::new(0)),
        ranges: Arc::new(AtomicUsize::new(0)),
    };
    let pinned = publish_images(&fixture, storage).await;
    let member = select_pack(&fixture, storage, pinned).await;
    let original = fixture.candidate(pinned).await;
    assert_eq!(original.assets().len(), 2);
    assert_eq!(original.body.price_amount, 175);
    let claim = prepare_book(url, &fixture.catalog, book, session, 1).await;
    let opening = ScheduledTariffOpening {
        owner,
        claim: &claim,
        expected: &original.body,
    };
    reject_failures(&fixture, storage, opening, &original).await;
    placement_race(&fixture, storage, opening, &original, &member).await;
    let fresh = fixture.candidate(pinned).await;
    let mut expected = original.clone();
    expected.body.placement_generation += 2;
    assert_eq!(fresh, expected);
    let good = fixture.source(storage, Effect::Normal, RangeMode::Normal);
    let result = run_verified_scheduled_tariff_step(&fixture.books, &good, &claim)
        .await
        .unwrap();
    let ScheduledTariffStep::Opened {
        receipt_id,
        pinned: opened,
    } = result
    else {
        panic!("ordered illustrated PACK opening required");
    };
    assert_eq!(opened, pinned);
    let forbidden = fixture.source(storage, Effect::Forbidden, RangeMode::Forbidden);
    let replay = ScheduledTariffOpening {
        expected: &fresh.body,
        ..opening
    };
    assert_eq!(
        open_verified_scheduled_illustrated_tariff(&fixture.books, &forbidden, replay, &fresh)
            .await
            .unwrap(),
        receipt_id
    );
    assert_eq!(fixture.reads(), (5, 8));
    expected.body.price_amount = 0;
    expected.body.chapter_revision += 1;
    assert_eq!(fixture.candidate(pinned).await, expected);
    assert_eq!(slot_state(url, book), "0|1|t|1");
    check_receipt(&fixture, &fresh, receipt_id);
    println!("DROP_U_TARIFF_SCHEDULED_ILLUSTRATED_PACK_OK");
    Box::pin(verify_reader(&fixture, storage, pinned, base_app)).await;
}

async fn verify_reader(
    fixture: &Fixture<'_>,
    storage: Storage<'_>,
    pinned: ChapterVersionRef,
    base_app: &Router,
) {
    let (_, store, kek, _) = storage;
    let signer = Arc::new(
        PgPrivateDelivery::new(
            fixture.catalog.pool(),
            store.clone(),
            kek.clone(),
            STORE.to_owned(),
        )
        .unwrap(),
    );
    let app = |mode| {
        let source = Arc::new(fixture.source(storage, Effect::Normal, mode));
        tor_web::free_reader_http::VerifiedReaderRuntime::new(
            signer.clone(),
            ENDPOINT.to_owned(),
            (source, signer.clone()),
        )
        .attach(
            base_app.clone(),
            PgAccounts::from_pool(fixture.catalog.pool()),
            (false, ORIGIN.to_owned()),
        )
        .unwrap()
    };
    let chapter = pinned.chapter_id.get();
    let version = pinned.version_id.get();
    let path = format!("/api/v1/chapters/{chapter}/free-grant?format=source");
    let good = app(RangeMode::Normal);
    let response = http_get(&good, &path, None, false).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap()
            .as_ref(),
        BODY_TEXT.as_bytes()
    );
    assert_eq!(fixture.reads(), (6, 8));
    let expected = hex::decode(PNG).unwrap();
    for asset in [FIRST_IMAGE, SECOND_IMAGE] {
        let path = format!("/api/v1/chapters/{chapter}/free-assets/{asset}?version_id={version}");
        assert_image(http_get(&good, &path, None, false).await, &expected).await;
    }
    let missing = app(RangeMode::Missing);
    let response = http_get(&missing, &path, None, false).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(to_bytes(response.into_body(), 8192)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(fixture.reads(), (7, 8));
    println!("DROP_U_RUNTIME_VERIFIED_READER_OK");
}
