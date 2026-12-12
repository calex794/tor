//! Deterministic races after real provider reads, before the tariff CAS.
use super::*;
use tokio::sync::Barrier;

pub(super) enum Fence {
    Both(Barrier),
    Pause(Arc<Barrier>, Arc<Barrier>),
    Mutate { url: String, sql: String },
}

pub(super) struct FencedStore {
    inner: ReadOnlyStore,
    fence: Fence,
}

#[async_trait::async_trait]
impl PrivateObjectStore for FencedStore {
    async fn put_immutable(&self, _: &ObjectRef, _: &[u8]) -> Result<(), StorageError> {
        panic!("scheduled tariff opening must not PUT")
    }

    async fn head_verified(&self, _: &ObjectRef) -> Result<bool, StorageError> {
        panic!("actual bytes required")
    }

    async fn get_verified(&self, object: &ObjectRef) -> Result<Vec<u8>, StorageError> {
        let bytes = self.inner.get_verified(object).await?;
        match &self.fence {
            Fence::Both(barrier) => {
                barrier.wait().await;
            }
            Fence::Pause(arrived, resume) => {
                arrived.wait().await;
                resume.wait().await;
            }
            Fence::Mutate { url, sql } => {
                pg(url, sql);
            }
        }
        Ok(bytes)
    }

    async fn presign_verified(
        &self,
        _: &ObjectRef,
        _: Duration,
    ) -> Result<SecretValue, StorageError> {
        panic!("opening must not sign")
    }
}

pub(super) fn fenced_source(
    fixture: &Fixture<'_>,
    store: &S3PrivateStore,
    kek: &Arc<ContentKek>,
    fence: Fence,
) -> PgSelectedChapterSource<FencedStore> {
    PgSelectedChapterSource::new(
        Arc::new(
            PgPrivateDelivery::new(
                fixture.catalog.pool(),
                FencedStore {
                    inner: ReadOnlyStore {
                        inner: store.clone(),
                        reads: fixture.reads.clone(),
                        unavailable: false,
                    },
                    fence,
                },
                kek.clone(),
                STORE.to_owned(),
            )
            .unwrap(),
        ),
        Arc::new(NoRange),
    )
}

pub(super) async fn verify(
    url: &str,
    (owner, session): (i64, &str),
    (store, kek): (&S3PrivateStore, &Arc<ContentKek>),
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let book = scalar(
        url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:drop-u-scheduled-fences','ru','Scheduled fences','public',{owner},'basic') RETURNING id"
        ),
    );
    let reads = Arc::new(AtomicUsize::new(0));
    let failed_reads = Arc::new(AtomicUsize::new(0));
    let fixture = Fixture {
        url,
        book,
        owner,
        books: PgPaidStorage::new(catalog.pool()),
        source: source(&catalog, store, kek, false, reads.clone()),
        failed: source(&catalog, store, kek, true, failed_reads.clone()),
        catalog,
        reads,
        failed_reads,
    };
    let first = publish(&fixture, store, kek, 1).await;
    let second = publish(&fixture, store, kek, 2).await;
    let claim = prepare_book(url, &fixture.catalog, book, session, 2).await;
    duplicate(&fixture, (store, kek), &claim, &first).await;
    let authoring = PgAuthoring::new(fixture.catalog.pool());
    let resumed = authoring
        .resume_paid_opening_claim(&claim)
        .await
        .unwrap()
        .unwrap();
    reject_stale(&fixture, (store, kek), &resumed, &second).await;
    println!("DROP_U_TARIFF_SCHEDULED_MID_READ_FENCES_OK");
}

async fn duplicate(
    fixture: &Fixture<'_>,
    (store, kek): (&S3PrivateStore, &Arc<ContentKek>),
    claim: &PaidOpeningSlotClaim,
    first: &TariffCandidate,
) {
    let gate = fenced_source(fixture, store, kek, Fence::Both(Barrier::new(2)));
    let opening = ScheduledTariffOpening {
        owner: fixture.owner,
        claim,
        expected: first,
    };
    let (a, b) = tokio::join!(
        open_verified_scheduled_tariff(&fixture.books, &gate, opening),
        open_verified_scheduled_tariff(&fixture.books, &gate, opening)
    );
    assert_eq!(a.unwrap(), b.unwrap());
    assert_eq!(fixture.reads.load(Ordering::SeqCst), 2);
    fixture.assert_opened(first).await;
    assert_eq!(fixture.counters(), "1|1|f|1|0|2");
}

async fn reject_stale(
    fixture: &Fixture<'_>,
    (store, kek): (&S3PrivateStore, &Arc<ContentKek>),
    claim: &PaidOpeningSlotClaim,
    second: &TariffCandidate,
) {
    let opening = ScheduledTariffOpening {
        owner: fixture.owner,
        claim,
        expected: second,
    };
    let chapter = second.pinned.chapter_id.get();
    let hold = fenced_source(
        fixture,
        store,
        kek,
        Fence::Mutate {
            url: fixture.url.to_owned(),
            sql: format!("UPDATE chapters SET admin_hold=true WHERE id={chapter}"),
        },
    );
    assert_eq!(
        open_verified_scheduled_tariff(&fixture.books, &hold, opening).await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(fixture.counters(), "1|1|f|1|0|2");
    pg(
        fixture.url,
        &format!("UPDATE chapters SET admin_hold=false WHERE id={chapter}"),
    );
    assert_eq!(fixture.candidate(second.pinned).await, *second);
    let expired = fenced_source(
        fixture,
        store,
        kek,
        Fence::Mutate {
            url: fixture.url.to_owned(),
            sql: format!(
                "UPDATE book_paid_free_opening_slots SET lease_expires_at=clock_timestamp()-INTERVAL '1 second'
                 WHERE book_id={} AND policy_revision={} AND closed_at IS NULL",
                fixture.book, claim.policy_revision
            ),
        },
    );
    assert_eq!(
        open_verified_scheduled_tariff(&fixture.books, &expired, opening).await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(fixture.reads.load(Ordering::SeqCst), 4);
    assert_eq!(fixture.counters(), "1|1|f|1|0|2");
    assert_eq!(fixture.candidate(second.pinned).await, *second);
    finish_reclaimed(fixture, opening).await;
}

async fn finish_reclaimed(fixture: &Fixture<'_>, old: ScheduledTariffOpening<'_>) {
    let authoring = PgAuthoring::new(fixture.catalog.pool());
    let now = scalar(
        fixture.url,
        "SELECT floor(extract(epoch FROM clock_timestamp()))::bigint",
    );
    let claim = authoring
        .claim_bound_paid_opening_slot_at(now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claim.book_id, old.claim.book_id);
    assert_eq!(claim.policy_revision, old.claim.policy_revision);
    assert_eq!(claim.target_unix, old.claim.target_unix);
    assert_eq!(claim.claim_epoch, old.claim.claim_epoch + 1);
    assert_eq!(claim.verified_chapters, 1);
    assert_eq!(
        open_verified_scheduled_tariff(&fixture.books, &fixture.source, old).await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(fixture.reads.load(Ordering::SeqCst), 4);
    let next = ScheduledTariffOpening {
        claim: &claim,
        ..old
    };
    open_verified_scheduled_tariff(&fixture.books, &fixture.source, next)
        .await
        .unwrap();
    fixture.assert_opened(old.expected).await;
    assert_eq!(fixture.reads.load(Ordering::SeqCst), 5);
    assert_eq!(fixture.counters(), "0|2|t|2|0|2");
}
