//! Real PG/MinIO inert selection and rollback of the exact ciphertext.
use super::*;

pub(super) async fn verify(
    url: &str,
    catalog: &PgEncryptedPackCatalog,
    packs: &S3EncryptedPackStore,
    store: &S3PrivateStore,
    sources: &[(EncryptedPackMember, Vec<u8>)],
    pack_id: &ObjectId,
) {
    let (member, original) = &sources[0];
    let (neighbor, _) = &sources[1];
    let before = catalog.selection(member, STORE).await.unwrap();
    assert_eq!(before.generation, 0);
    assert!(before.pack.is_none());

    // Two first promotions on one edition: exactly one may win.
    let (left, right) = tokio::join!(
        catalog.compare_and_select(member, STORE, 0, Some(pack_id)),
        catalog.compare_and_select(member, STORE, 0, Some(pack_id)),
    );
    assert_ne!(left.unwrap(), right.unwrap());
    let selected = catalog.selection(member, STORE).await.unwrap();
    assert_eq!(selected.generation, 1);
    let frame = selected.pack.as_ref().unwrap();
    assert_eq!(frame.member(), member);
    assert_eq!(frame.target().id(), pack_id);
    assert_eq!(packs.fetch_frame(frame).await.unwrap(), *original);
    assert_eq!(catalog.selection(member, STORE).await.unwrap(), selected);
    assert_eq!(store.get_verified(&member.object).await.unwrap(), *original);
    assert!(catalog
        .selection(neighbor, STORE)
        .await
        .unwrap()
        .pack
        .is_none());

    // An edition/object mismatch and a missing candidate cannot select PACK.
    let mut wrong = member.clone();
    wrong.object.sha256_ciphertext[0] ^= 1;
    assert!(catalog.selection(&wrong, STORE).await.is_err());
    let missing = ObjectId::parse(WRONG).unwrap();
    assert_eq!(
        catalog
            .compare_and_select(neighbor, STORE, 0, Some(&missing))
            .await,
        Err(StorageError::Conflict)
    );
    assert_eq!(
        catalog.selection(neighbor, STORE).await.unwrap().generation,
        0
    );
    let chapter = member.pinned.chapter_id.get();
    let version = member.pinned.version_id.get();
    denied(
        url,
        &format!("UPDATE encrypted_edition_placement_selection SET generation=4,pack_id=NULL WHERE chapter_id={chapter} AND version_id={version}"),
        "advance by one",
    );
    denied(
        url,
        &format!("DELETE FROM encrypted_edition_placement_selection WHERE chapter_id={chapter} AND version_id={version}"),
        "cannot be deleted",
    );

    // A stale generation cannot roll back; a valid rollback advances to 2.
    assert!(!catalog
        .compare_and_select(member, STORE, 0, None)
        .await
        .unwrap());
    assert!(catalog
        .compare_and_select(member, STORE, 1, None)
        .await
        .unwrap());
    let restored = catalog.selection(member, STORE).await.unwrap();
    assert_eq!(restored.generation, 2);
    assert!(restored.pack.is_none());
    assert_ne!(restored, before);
    assert!(!catalog
        .compare_and_select(member, STORE, 1, Some(pack_id))
        .await
        .unwrap());
    assert!(catalog
        .compare_and_select(member, STORE, 2, Some(pack_id))
        .await
        .unwrap());
    let reselected = catalog.selection(member, STORE).await.unwrap();
    assert_eq!(reselected.generation, 3);
    assert_ne!(reselected, selected);
    assert_eq!(
        packs
            .fetch_frame(reselected.pack.as_ref().unwrap())
            .await
            .unwrap(),
        *original
    );
    assert!(catalog
        .compare_and_select(member, STORE, 3, None)
        .await
        .unwrap());
    assert_eq!(
        catalog.selection(member, STORE).await.unwrap().generation,
        4
    );
    assert_eq!(store.get_verified(&member.object).await.unwrap(), *original);
    println!("DROP_U_ENCRYPTED_PACK_SELECTION_OK");
}
