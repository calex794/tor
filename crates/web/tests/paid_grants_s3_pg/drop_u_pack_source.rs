//! Actual C -> G selected source against disposable PG18 and MinIO.
//! The injected race changes real PG generations during real Range I/O.
use super::*;

#[cfg(feature = "s3-free")]
#[path = "drop_u_selected_reader_http.rs"]
mod selected_reader_http;
#[path = "drop_u_tariff_candidate.rs"]
mod tariff_candidate;
#[path = "drop_u_tariff_checkout.rs"]
mod tariff_checkout;
#[path = "drop_u_tariff_guest_prefix.rs"]
mod tariff_guest_prefix;
#[path = "drop_u_tariff_layer.rs"]
mod tariff_layer;
#[path = "drop_u_tariff_refund.rs"]
mod tariff_refund;
#[path = "drop_u_tariff_saved.rs"]
mod tariff_saved;
#[path = "drop_u_tariff_seo.rs"]
mod tariff_seo;
use tor_contracts::paid_delivery::{DeliveryError, VerifiedChapterSourcePort};
use tor_reading::{
    repositories::free_s3_ref::PgFreeS3Ref,
    services::paid_delivery::{
        issue_current_encrypted_free_grant, read_current_encrypted_free_source,
        CurrentEncryptedFreePort,
    },
};
use tor_storage::{
    repositories::paid_delivery::{
        PgSelectedChapterSource, PgSelectedSingleDelivery, SelectedCipherPlacement,
    },
    services::encrypted_pack::{EncryptedPackFrame, EncryptedPackFrameStore},
};

struct FailingRange;

#[async_trait::async_trait]
impl EncryptedPackFrameStore for FailingRange {
    async fn fetch_encrypted_frame(&self, _: &EncryptedPackFrame) -> Result<Vec<u8>, StorageError> {
        Err(StorageError::Unavailable)
    }
}

struct MovingRange {
    packs: S3EncryptedPackStore,
    catalog: PgEncryptedPackCatalog,
    generation: i64,
}

#[async_trait::async_trait]
impl EncryptedPackFrameStore for MovingRange {
    async fn fetch_encrypted_frame(
        &self,
        frame: &EncryptedPackFrame,
    ) -> Result<Vec<u8>, StorageError> {
        let bytes = self.packs.fetch_frame(frame).await?;
        // Restore and reselect the same PACK before the caller rechecks.
        // Object, version, digest and range all remain equal; only generation
        // differs. A stale read must return no plaintext.
        assert!(
            self.catalog
                .compare_and_select(frame.member(), STORE, self.generation, None)
                .await?
        );
        assert!(
            self.catalog
                .compare_and_select(
                    frame.member(),
                    STORE,
                    self.generation + 1,
                    Some(frame.target().id()),
                )
                .await?
        );
        Ok(bytes)
    }
}

async fn read(
    authority: &PgFreeS3Ref,
    source: &dyn VerifiedChapterSourcePort,
    member: &EncryptedPackMember,
) -> Result<Option<String>, DeliveryError> {
    read_current_encrypted_free_source(authority, source, member.pinned, None).await
}

pub(super) async fn verify(
    url: &str,
    store: &S3PrivateStore,
    kek: &Arc<ContentKek>,
    (packs, client): (&S3EncryptedPackStore, &Client),
    member: &EncryptedPackMember,
    pack_id: &ObjectId,
) {
    #[cfg(not(feature = "s3-free"))]
    let _ = client;
    let catalog = PgCatalog::connect(url).await.unwrap();
    let pool = catalog.pool().clone();
    let selections = PgEncryptedPackCatalog::new(pool.clone());
    let authority = PgFreeS3Ref::new(pool.clone());
    let delivery = Arc::new(
        PgPrivateDelivery::new(pool.clone(), store.clone(), kek.clone(), STORE.to_owned()).unwrap(),
    );
    let source = PgSelectedChapterSource::new(delivery.clone(), Arc::new(packs.clone()));
    let failed = PgSelectedChapterSource::new(delivery.clone(), Arc::new(FailingRange));
    let before = selections.selection(member, STORE).await.unwrap();
    assert_eq!(before.generation, 4);
    assert!(before.pack.is_none());
    let direct = PgSelectedSingleDelivery::new(delivery.clone());
    let initial = authority
        .current_encrypted_free(member.pinned.chapter_id, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        direct.placement(&initial.encrypted).await.unwrap(),
        SelectedCipherPlacement::Single { generation: 4 }
    );
    let grant = issue_current_encrypted_free_grant(
        &authority,
        &direct,
        member.pinned.chapter_id,
        None,
    )
    .await
    .unwrap();
    assert_eq!(grant.pinned, member.pinned);
    assert_eq!(
        grant.content.object_sha256,
        hex::encode(member.object.sha256_ciphertext)
    );
    let tariff = tariff_candidate::single(url, member).await;
    let expected = Some("PACK catalog member 1 😀".to_owned());
    assert_eq!(read(&authority, &source, member).await.unwrap(), expected);
    #[cfg(feature = "s3-free")]
    let (reader, unavailable, hybrid, hybrid_unavailable) =
        selected_reader_http::routers(&catalog, client, &delivery, packs);
    #[cfg(feature = "s3-free")]
    {
        selected_reader_http::verify(&unavailable, member, true).await;
        selected_reader_http::verify_hybrid(&hybrid_unavailable, member, true, true).await;
    }
    assert!(selections
        .compare_and_select(member, STORE, 4, Some(pack_id))
        .await
        .unwrap());
    assert_eq!(read(&authority, &source, member).await.unwrap(), expected);
    #[cfg(feature = "s3-free")]
    {
        selected_reader_http::verify(&reader, member, true).await;
        selected_reader_http::verify(&unavailable, member, false).await;
        selected_reader_http::verify_hybrid(&hybrid, member, false, true).await;
        selected_reader_http::verify_hybrid(&hybrid_unavailable, member, false, false).await;
    }
    assert_eq!(
        direct.placement(&initial.encrypted).await.unwrap(),
        SelectedCipherPlacement::Pack { generation: 5 }
    );
    assert!(matches!(
        issue_current_encrypted_free_grant(&authority, &direct, member.pinned.chapter_id, None)
            .await,
        Err(DeliveryError::Conflict)
    ));
    tariff_candidate::selected(url, member, pack_id, tariff).await;
    tariff_candidate::atomic(url, member, &source, &failed).await;
    tariff_candidate::concurrent_switches(url, member, &source).await;
    tariff_checkout::verify(url, member, &source).await;
    tariff_guest_prefix::verify(url, member, &source, true).await;
    tariff_saved::verify(url, member, &source, Some(&failed)).await;

    // Selected PACK failure must not silently return the old SINGLE.
    assert_eq!(
        read(&authority, &failed, member).await,
        Err(DeliveryError::Unavailable)
    );
    assert_eq!(
        read(&authority, delivery.as_ref(), member).await.unwrap(),
        expected
    );
    let moving = PgSelectedChapterSource::new(
        delivery.clone(),
        Arc::new(MovingRange {
            packs: packs.clone(),
            catalog: PgEncryptedPackCatalog::new(pool.clone()),
            generation: 5,
        }),
    );
    assert_eq!(
        read(&authority, &moving, member).await,
        Err(DeliveryError::Conflict)
    );
    let after = selections.selection(member, STORE).await.unwrap();
    assert_eq!(after.generation, 7);
    assert_eq!(after.pack.as_ref().unwrap().target().id(), pack_id);
    assert_eq!(read(&authority, &source, member).await.unwrap(), expected);
    let moving = PgSelectedChapterSource::new(
        delivery,
        Arc::new(MovingRange {
            packs: packs.clone(),
            catalog: PgEncryptedPackCatalog::new(pool),
            generation: 7,
        }),
    );
    tariff_candidate::reject_moving(url, member, &moving).await;
    assert!(selections
        .compare_and_select(member, STORE, 9, None)
        .await
        .unwrap());
    assert_eq!(
        direct.placement(&initial.encrypted).await.unwrap(),
        SelectedCipherPlacement::Single { generation: 10 }
    );
    assert!(
        issue_current_encrypted_free_grant(&authority, &direct, member.pinned.chapter_id, None)
            .await
            .is_ok()
    );
    #[cfg(feature = "s3-free")]
    selected_reader_http::verify_hybrid(&hybrid, member, true, true).await;
    // Explicit rollback is different from automatic fallback.
    assert_eq!(read(&authority, &failed, member).await.unwrap(), expected);
    // SINGLE must work even when the unused PACK provider is unavailable.
    tariff_candidate::concurrent_switches(url, member, &failed).await;
    tariff_checkout::verify(url, member, &failed).await;
    tariff_guest_prefix::verify(url, member, &failed, false).await;
    tariff_seo::verify(url, member, pack_id, &source, &selections).await;
    tariff_saved::verify(url, member, &failed, None).await;
    tariff_layer::verify(url, member, pack_id, &source, &failed, &selections).await;
    tariff_refund::verify(url, member, pack_id, &source, &failed, &selections).await;
    println!("DROP_U_TARIFF_SAVED_SINGLE_PACK_OK");
    println!("DROP_U_TARIFF_GUEST_PREFIX_SINGLE_PACK_OK");
    println!("DROP_U_TARIFF_CHECKOUT_BOTH_ORDERS_OK");
    println!("DROP_U_TARIFF_PURCHASED_SINGLE_PACK_OK");
    println!("DROP_U_TARIFF_SINGLE_PACK_RACES_OK");
    println!("DROP_U_ENCRYPTED_PACK_VERIFIED_SOURCE_OK");
}
