//! Actual MinIO text and image reads; inject only the asset read failure.
use super::*;
use tor_books::services::authoring::AuthorError;
use tor_contracts::paid_delivery::{EncryptedObjectKind, ObjectRef, SecretValue};
use tor_storage::{
    domain::provider::StorageError,
    repositories::paid_delivery::PgSelectedChapterSource,
    services::encrypted_pack::{EncryptedPackFrame, EncryptedPackFrameStore},
};
use tor_web::paid_author_publish::verify_illustrated_tariff_candidate;

struct NoRange;

#[async_trait::async_trait]
impl EncryptedPackFrameStore for NoRange {
    async fn fetch_encrypted_frame(&self, _: &EncryptedPackFrame) -> Result<Vec<u8>, StorageError> {
        Err(StorageError::Unavailable)
    }
}

struct BrokenImage {
    inner: S3PrivateStore,
    corrupt: bool,
}

#[async_trait::async_trait]
impl PrivateObjectStore for BrokenImage {
    async fn put_immutable(&self, _: &ObjectRef, _: &[u8]) -> Result<(), StorageError> {
        panic!("read-only preflight must not write");
    }

    async fn head_verified(&self, _: &ObjectRef) -> Result<bool, StorageError> {
        panic!("actual bytes required");
    }

    async fn get_verified(&self, object: &ObjectRef) -> Result<Vec<u8>, StorageError> {
        if object.kind != EncryptedObjectKind::ChapterAsset {
            return self.inner.get_verified(object).await;
        }
        if !self.corrupt {
            return Err(StorageError::Unavailable);
        }
        let mut bytes = self.inner.get_verified(object).await?;
        *bytes.last_mut().unwrap() ^= 1;
        Ok(bytes)
    }

    async fn presign_verified(
        &self,
        _: &ObjectRef,
        _: Duration,
    ) -> Result<SecretValue, StorageError> {
        panic!("preflight must not sign");
    }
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
    let source = PgSelectedChapterSource::new(
        Arc::new(
            PgPrivateDelivery::new(pool.clone(), store.clone(), kek.clone(), STORE.to_owned())
                .unwrap(),
        ),
        Arc::new(NoRange),
    );
    let snapshot = books
        .inspect_owned_illustrated_tariff_candidate(owner, book, pinned)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(snapshot.body.price_amount, price);
    assert_eq!(snapshot.body.object_id.as_str(), BODY);
    assert_eq!(snapshot.assets.len(), 1);
    assert_eq!(snapshot.assets[0].ordinal, 1);
    assert_eq!(snapshot.assets[0].media_type, "image/png");
    assert_eq!(snapshot.assets[0].encrypted.object.object_id.as_str(), ASSET);
    assert_eq!(
        verify_illustrated_tariff_candidate(&books, &source, owner, book, pinned)
            .await
            .unwrap(),
        snapshot
    );
    assert_eq!(
        verify_illustrated_tariff_candidate(&books, &source, owner + 1, book, pinned).await,
        Err(AuthorError::Conflict)
    );
    for corrupt in [false, true] {
        let broken = PgSelectedChapterSource::new(
            Arc::new(
                PgPrivateDelivery::new(
                    pool.clone(),
                    BrokenImage {
                        inner: store.clone(),
                        corrupt,
                    },
                    kek.clone(),
                    STORE.to_owned(),
                )
                .unwrap(),
            ),
            Arc::new(NoRange),
        );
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
