//! Actual MinIO text and image reads; inject only the asset read failure.
use super::*;
use tor_books::{
    repositories::paid_storage::{IllustratedTariffCandidate, ManualTariffChange},
    services::authoring::AuthorError,
};
use tor_contracts::paid_delivery::{EncryptedObjectKind, ObjectRef, SecretValue};
use tor_storage::{
    domain::provider::StorageError,
    repositories::paid_delivery::PgSelectedChapterSource,
    services::encrypted_pack::{EncryptedPackFrame, EncryptedPackFrameStore},
};
use tor_web::paid_author_publish::{
    switch_verified_illustrated_tariff, verify_illustrated_tariff_candidate,
};

struct NoRange;

#[async_trait::async_trait]
impl EncryptedPackFrameStore for NoRange {
    async fn fetch_encrypted_frame(&self, _: &EncryptedPackFrame) -> Result<Vec<u8>, StorageError> {
        Err(StorageError::Unavailable)
    }
}

#[derive(Clone, Copy)]
enum ReadMode {
    Normal,
    Missing,
    Corrupt,
    Forbidden,
}

struct WitnessStore {
    inner: S3PrivateStore,
    mode: ReadMode,
}

#[async_trait::async_trait]
impl PrivateObjectStore for WitnessStore {
    async fn put_immutable(&self, _: &ObjectRef, _: &[u8]) -> Result<(), StorageError> {
        panic!("read-only preflight must not write");
    }

    async fn head_verified(&self, _: &ObjectRef) -> Result<bool, StorageError> {
        panic!("actual bytes required");
    }

    async fn get_verified(&self, object: &ObjectRef) -> Result<Vec<u8>, StorageError> {
        assert!(
            !matches!(self.mode, ReadMode::Forbidden),
            "replay must not read S3"
        );
        if object.kind != EncryptedObjectKind::ChapterAsset {
            return self.inner.get_verified(object).await;
        }
        match self.mode {
            ReadMode::Missing => Err(StorageError::Unavailable),
            ReadMode::Corrupt => {
                let mut bytes = self.inner.get_verified(object).await?;
                *bytes.last_mut().unwrap() ^= 1;
                Ok(bytes)
            }
            ReadMode::Normal => self.inner.get_verified(object).await,
            ReadMode::Forbidden => unreachable!(),
        }
    }

    async fn presign_verified(
        &self,
        _: &ObjectRef,
        _: Duration,
    ) -> Result<SecretValue, StorageError> {
        panic!("preflight must not sign");
    }
}

fn source(
    catalog: &PgCatalog,
    store: &S3PrivateStore,
    kek: &Arc<ContentKek>,
    mode: ReadMode,
) -> PgSelectedChapterSource<WitnessStore> {
    PgSelectedChapterSource::new(
        Arc::new(
            PgPrivateDelivery::new(
                catalog.pool(),
                WitnessStore {
                    inner: store.clone(),
                    mode,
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
    owner: i64,
    book: i64,
    pinned: ChapterVersionRef,
    store: &S3PrivateStore,
    kek: &Arc<ContentKek>,
    price: i64,
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let pool = catalog.pool().clone();
    let books = PgPaidStorage::new(pool.clone());
    let verified = source(&catalog, store, kek, ReadMode::Normal);
    let snapshot = books
        .inspect_owned_illustrated_tariff_candidate(owner, book, pinned)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(snapshot.body.price_amount, price);
    assert_eq!(snapshot.body.object_id.as_str(), BODY);
    assert_eq!(snapshot.assets().len(), 1);
    assert_eq!(snapshot.assets()[0].ordinal, 1);
    assert_eq!(snapshot.assets()[0].media_type, "image/png");
    assert_eq!(
        snapshot.assets()[0].encrypted.object.object_id.as_str(),
        ASSET
    );
    assert_eq!(
        verify_illustrated_tariff_candidate(&books, &verified, owner, book, pinned)
            .await
            .unwrap(),
        snapshot
    );
    assert_eq!(
        verify_illustrated_tariff_candidate(&books, &verified, owner + 1, book, pinned).await,
        Err(AuthorError::Conflict)
    );
    for mode in [ReadMode::Missing, ReadMode::Corrupt] {
        let broken = source(&catalog, store, kek, mode);
        assert_eq!(
            verify_illustrated_tariff_candidate(&books, &broken, owner, book, pinned).await,
            Err(AuthorError::Unavailable)
        );
    }
    assert_eq!(
        books
            .inspect_owned_illustrated_tariff_candidate(owner, book, pinned)
            .await
            .unwrap()
            .unwrap(),
        snapshot
    );
    let chapter = pinned.chapter_id.get();
    assert_eq!(
        scalar(
            url,
            &format!(
                "SELECT count(*) FROM chapter_tariff_transition_receipts WHERE chapter_id={chapter}"
            ),
        ),
        0
    );
}

async fn candidate(
    books: &PgPaidStorage,
    owner: i64,
    book: i64,
    pinned: ChapterVersionRef,
) -> IllustratedTariffCandidate {
    books
        .inspect_owned_illustrated_tariff_candidate(owner, book, pinned)
        .await
        .unwrap()
        .unwrap()
}

fn count_receipts(url: &str, pinned: ChapterVersionRef) -> i64 {
    let chapter = pinned.chapter_id.get();
    scalar(
        url,
        &format!(
            "SELECT count(*) FROM chapter_tariff_transition_receipts WHERE chapter_id={chapter}"
        ),
    )
}

async fn reject_bad_images(
    books: &PgPaidStorage,
    catalog: &PgCatalog,
    (store, kek): (&S3PrivateStore, &Arc<ContentKek>),
    command: ManualTariffChange<'_>,
    snapshot: &IllustratedTariffCandidate,
) {
    for mode in [ReadMode::Missing, ReadMode::Corrupt] {
        let broken = source(catalog, store, kek, mode);
        assert_eq!(
            switch_verified_illustrated_tariff(books, &broken, command, snapshot).await,
            Err(AuthorError::Unavailable)
        );
    }
    assert_eq!(
        books
            .replay_illustrated_manual_tariff(command, snapshot)
            .await
            .unwrap(),
        None
    );
}

/// Exercise the inactive writer without permitting S3 PUT, HEAD or signing.
pub(super) async fn verify_switches(
    url: &str,
    owner: i64,
    book: i64,
    pinned: ChapterVersionRef,
    store: &S3PrivateStore,
    kek: &Arc<ContentKek>,
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let pool = catalog.pool().clone();
    let books = PgPaidStorage::new(pool.clone());
    let verified = source(&catalog, store, kek, ReadMode::Normal);
    let no_read = source(&catalog, store, kek, ReadMode::Forbidden);
    let initial = candidate(&books, owner, book, pinned).await;
    assert_eq!(initial.body.price_amount, 0);
    let count = count_receipts(url, pinned);
    let paid_key = generate_session_token();
    let close = ManualTariffChange {
        actor: owner,
        book,
        expected: &initial.body,
        new_price: 175,
        command_key: &paid_key,
    };
    reject_bad_images(&books, &catalog, (store, kek), close, &initial).await;
    assert_eq!(candidate(&books, owner, book, pinned).await, initial);
    assert_eq!(count_receipts(url, pinned), count);
    let first = switch_verified_illustrated_tariff(&books, &verified, close, &initial)
        .await
        .unwrap();
    let paid = candidate(&books, owner, book, pinned).await;
    let mut expected = initial.clone();
    expected.body.price_amount = 175;
    expected.body.chapter_revision += 1;
    assert_eq!(paid, expected);
    let open_key = generate_session_token();
    let open = ManualTariffChange {
        expected: &paid.body,
        new_price: 0,
        command_key: &open_key,
        ..close
    };
    reject_bad_images(&books, &catalog, (store, kek), open, &paid).await;
    assert_eq!(candidate(&books, owner, book, pinned).await, paid);
    assert_eq!(count_receipts(url, pinned), count + 1);
    let second = switch_verified_illustrated_tariff(&books, &verified, open, &paid)
        .await
        .unwrap();
    assert_ne!(first, second);
    expected.body.price_amount = 0;
    expected.body.chapter_revision += 1;
    assert_eq!(candidate(&books, owner, book, pinned).await, expected);
    assert_eq!(count_receipts(url, pinned), count + 2);
    assert_eq!(
        switch_verified_illustrated_tariff(&books, &no_read, close, &initial)
            .await
            .unwrap(),
        first
    );
    assert_eq!(
        switch_verified_illustrated_tariff(&books, &no_read, open, &paid)
            .await
            .unwrap(),
        second
    );
    assert_eq!(
        books.replay_manual_tariff(close).await,
        Err(AuthorError::Conflict)
    );
    check_receipts(url, pinned, first, second);
    println!("DROP_U_TARIFF_ILLUSTRATED_ATOMIC_OK");
}

fn check_receipts(url: &str, pinned: ChapterVersionRef, first: i64, second: i64) {
    let chapter = pinned.chapter_id.get();
    let version = pinned.version_id.get();
    assert_eq!(
        scalar(
            url,
            &format!(
                "SELECT count(*) FROM chapter_tariff_transition_receipts
                 WHERE id IN ({first},{second}) AND chapter_id={chapter}
                   AND version_id={version} AND object_id='{BODY}'
                   AND asset_snapshot=chapter_tariff_asset_snapshot(chapter_id,version_id)
                   AND jsonb_array_length(asset_snapshot)=1
                   AND asset_snapshot->0->>'object_id'='{ASSET}'"
            ),
        ),
        2
    );
    assert_eq!(
        scalar(
            url,
            &format!("SELECT count(*) FROM chapter_versions WHERE chapter_id={chapter}")
        ),
        1
    );
    assert_eq!(
        scalar(
            url,
            &format!(
                "SELECT count(*) FROM chapter_version_assets WHERE chapter_id={chapter}
                 AND version_id={version} AND storage_object_id='{ASSET}'"
            ),
        ),
        1
    );
}
