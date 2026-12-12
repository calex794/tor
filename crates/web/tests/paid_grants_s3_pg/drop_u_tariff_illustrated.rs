//! Actual MinIO text and image reads; inject only the asset read failure.
use super::*;
use tor_books::{
    repositories::paid_storage::{
        IllustratedTariffCandidate, ManualTariffChange, ScheduledTariffOpening,
    },
    services::authoring::AuthorError,
};
use tor_contracts::paid_delivery::{Actor, EncryptedObjectKind, ObjectRef, SecretValue};
use tor_reading::services::paid_delivery::{
    issue_paid_asset_grant, read_paid_encrypted_asset_source, read_paid_encrypted_chapter_source,
};
use tor_storage::{
    domain::provider::StorageError,
    repositories::paid_delivery::PgSelectedChapterSource,
    services::encrypted_pack::{EncryptedPackFrame, EncryptedPackFrameStore},
};
use tor_web::paid_author_publish::{
    open_verified_scheduled_illustrated_tariff, switch_verified_illustrated_tariff,
    verify_illustrated_tariff_candidate,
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
    let (buyer, purchase) = buy_illustrated(url, &catalog, pinned).await;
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
    verify_purchased_images(url, &catalog, (store, kek), pinned, buyer, purchase).await;
    println!("DROP_U_TARIFF_ILLUSTRATED_ATOMIC_OK");
    println!("DROP_U_TARIFF_PURCHASED_ILLUSTRATED_OK");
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

async fn buy_illustrated(url: &str, catalog: &PgCatalog, pinned: ChapterVersionRef) -> (i64, i64) {
    let pool = catalog.pool();
    let accounts = PgAccounts::from_pool(pool.clone());
    let (buyer, _) = user(&accounts, "drop-u-tariff-illustrated-buyer@tor-ci.example").await;
    pg(
        url,
        &format!(
            "INSERT INTO reader_wallet_accounts(user_id,balance_minor,currency)
             VALUES({buyer},600,'RUB')"
        ),
    );
    let command = PurchaseCommand::new(
        PositiveId::new(buyer).unwrap(),
        WalletId::new(buyer).unwrap(),
        pinned,
        MoneyMinor::new(175).unwrap(),
        IdempotencyKey::parse(&generate_session_token()).unwrap(),
    )
    .unwrap();
    let receipt = PgCheckout::new(pool.clone())
        .checkout_once(&command)
        .await
        .unwrap();
    assert_eq!(receipt.pinned, pinned);
    assert_eq!(receipt.balance_after.get(), 425);
    (buyer, receipt.purchase_id.get())
}

async fn verify_purchased_images(
    url: &str,
    catalog: &PgCatalog,
    (store, kek): (&S3PrivateStore, &Arc<ContentKek>),
    pinned: ChapterVersionRef,
    buyer: i64,
    purchase: i64,
) {
    let pool = catalog.pool();
    let rights = PgDirectEntitlements::new(pool.clone());
    let books = PgPaidStorage::new(pool.clone());
    let assets = PgPaidAssets::new(pool.clone());
    let selected = source(catalog, store, kek, ReadMode::Normal);
    let image_source =
        PgPrivateDelivery::new(pool.clone(), store.clone(), kek.clone(), STORE.to_owned()).unwrap();
    let asset = ObjectId::parse(ASSET).unwrap();
    let actor = Actor {
        user_id: PositiveId::new(buyer).unwrap(),
    };
    let id = Some(PositiveId::new(purchase).unwrap());
    let text = read_paid_encrypted_chapter_source(
        &rights,
        &books,
        &selected,
        actor,
        pinned.chapter_id,
        id,
    )
    .await
    .unwrap();
    assert_eq!(text.pinned, pinned);
    assert_eq!(text.text, TEXT);
    let read = |actor| {
        read_paid_encrypted_asset_source(
            (&rights, &books, &assets, &image_source),
            actor,
            pinned,
            id,
            &asset,
        )
    };
    // G's historical binding is not a purchase grant. Exercise the
    // legacy C/D-authorized bearer path as well as the verified byte path.
    let grant = |actor| {
        issue_paid_asset_grant(
            &rights,
            &assets,
            &image_source,
            actor,
            pinned.chapter_id,
            id,
            &asset,
        )
    };
    let signed = grant(actor).await.unwrap();
    assert_eq!(signed.schema, "tor.paid_asset_delivery.v1");
    assert_eq!(signed.chapter_id, pinned.chapter_id.wire());
    assert_eq!(signed.version_id, pinned.version_id.wire());
    assert_eq!(signed.object_id, asset.as_str());
    decrypt_png(&signed.content);
    let (image, _) = read(actor).await.unwrap();
    assert_eq!(image.media_type, "image/png");
    assert_eq!(image.bytes, hex::decode(PNG).unwrap());
    // The existing legacy asset reference also remains version exact.
    assert!(assets
        .encrypted_for_pinned(pinned, &asset)
        .await
        .unwrap()
        .is_some());
    let (outsider, _) = user(
        &PgAccounts::from_pool(pool.clone()),
        "drop-u-tariff-illustrated-outsider@tor-ci.example",
    )
    .await;
    let outsider = Actor {
        user_id: PositiveId::new(outsider).unwrap(),
    };
    assert!(matches!(read(outsider).await, Err(DeliveryError::Denied)));
    assert!(matches!(grant(outsider).await, Err(DeliveryError::Denied)));
    pg(
        url,
        &format!(
            "INSERT INTO chapter_purchase_revocations(purchase_id,reversal_reference,reason)
             VALUES({purchase},'ci:drop-u-tariff-image:{purchase}','refund')"
        ),
    );
    assert!(matches!(read(actor).await, Err(DeliveryError::Denied)));
    assert!(matches!(grant(actor).await, Err(DeliveryError::Denied)));
    assert!(matches!(
        read_paid_encrypted_chapter_source(
            &rights,
            &books,
            &selected,
            actor,
            pinned.chapter_id,
            id,
        )
        .await,
        Err(DeliveryError::Denied)
    ));
}

/// Exercise the actual illustrated command after a reader has saved FREE.
/// Keep the existing browser/HTTP fixture on the same immutable edition.
pub(super) async fn close_after_save(
    url: &str,
    owner: i64,
    book: i64,
    pinned: ChapterVersionRef,
    store: &S3PrivateStore,
    kek: &Arc<ContentKek>,
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let books = PgPaidStorage::new(catalog.pool().clone());
    let verified = source(&catalog, store, kek, ReadMode::Normal);
    let before = candidate(&books, owner, book, pinned).await;
    assert_eq!(before.body.price_amount, 0);
    let count = count_receipts(url, pinned);
    let key = generate_session_token();
    let command = ManualTariffChange {
        actor: owner,
        book,
        expected: &before.body,
        new_price: 175,
        command_key: &key,
    };
    switch_verified_illustrated_tariff(&books, &verified, command, &before)
        .await
        .unwrap();
    let mut expected = before;
    expected.body.price_amount = 175;
    expected.body.chapter_revision += 1;
    assert_eq!(candidate(&books, owner, book, pinned).await, expected);
    assert_eq!(count_receipts(url, pinned), count + 1);
}

/// Verify the complete immutable image set with a real bound occurrence.
pub(super) async fn verify_scheduled(
    url: &str,
    (owner, session): (i64, &str),
    book: i64,
    pinned: ChapterVersionRef,
    (store, kek): (&S3PrivateStore, &Arc<ContentKek>),
) {
    use super::super::drop_u_tariff_scheduled::{prepare_book, slot_state};
    let catalog = PgCatalog::connect(url).await.unwrap();
    let books = PgPaidStorage::new(catalog.pool());
    close_after_save(url, owner, book, pinned, store, kek).await;
    let paid = candidate(&books, owner, book, pinned).await;
    let count = count_receipts(url, pinned);
    let claim = prepare_book(url, &catalog, book, session, 1).await;
    let opening = ScheduledTariffOpening {
        owner,
        claim: &claim,
        expected: &paid.body,
    };
    assert_eq!(slot_state(url, book), "1|0|f|0");
    // Text-only preflight cannot impersonate the full illustrated command.
    assert_eq!(
        books.preflight_scheduled_tariff(opening).await,
        Err(AuthorError::Conflict)
    );
    for mode in [ReadMode::Missing, ReadMode::Corrupt] {
        let broken = source(&catalog, store, kek, mode);
        assert_eq!(
            open_verified_scheduled_illustrated_tariff(&books, &broken, opening, &paid).await,
            Err(AuthorError::Unavailable)
        );
        assert_eq!(slot_state(url, book), "1|0|f|0");
        assert_eq!(count_receipts(url, pinned), count);
        assert_eq!(candidate(&books, owner, book, pinned).await, paid);
    }
    let good = source(&catalog, store, kek, ReadMode::Normal);
    let id = open_verified_scheduled_illustrated_tariff(&books, &good, opening, &paid)
        .await
        .unwrap();
    let no_read = source(&catalog, store, kek, ReadMode::Forbidden);
    assert_eq!(
        open_verified_scheduled_illustrated_tariff(&books, &no_read, opening, &paid)
            .await
            .unwrap(),
        id
    );
    assert_eq!(
        books.preflight_scheduled_tariff(opening).await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(slot_state(url, book), "0|1|t|1");
    assert_eq!(count_receipts(url, pinned), count + 1);
    let mut expected = paid;
    expected.body.price_amount = 0;
    expected.body.chapter_revision += 1;
    assert_eq!(candidate(&books, owner, book, pinned).await, expected);
    let chapter = pinned.chapter_id.get();
    let version = pinned.version_id.get();
    assert_eq!(
        scalar(
            url,
            &format!(
                "SELECT count(*) FROM chapter_tariff_transition_receipts
                 WHERE id={id} AND chapter_id={chapter} AND version_id={version}
                   AND command_key IS NULL AND authorization_id IS NOT NULL
                   AND asset_snapshot=chapter_tariff_asset_snapshot(chapter_id,version_id)
                   AND jsonb_array_length(asset_snapshot)=1"
            ),
        ),
        1
    );
    println!("DROP_U_TARIFF_SCHEDULED_ILLUSTRATED_OK");
}
