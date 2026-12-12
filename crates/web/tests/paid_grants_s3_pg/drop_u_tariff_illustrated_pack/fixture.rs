//! Setup of immutable chapter, assets and neighboring PACK frame.
use super::*;

pub(super) async fn publish_images(
    fixture: &Fixture<'_>,
    (registry, store, kek, _): Storage<'_>,
) -> ChapterVersionRef {
    let entry = save_chapter(SaveChapterRequest {
        book_id: fixture.book as u64,
        chapter_id: None,
        number: 1,
        expected_revision: 0,
        title: "Illustrated PACK",
        body: BODY_TEXT,
        access: "paid",
        price_amount: 175,
        command_key: &generate_session_token(),
    })
    .unwrap();
    let prepared = fixture
        .books
        .prepare_new_paid_chapter_bodyless(fixture.owner, &entry)
        .await
        .unwrap();
    let pinned = ChapterVersionRef {
        chapter_id: PositiveId::new(prepared.chapter_id).unwrap(),
        version_id: PositiveId::new(prepared.version_id).unwrap(),
    };
    let body = ObjectId::parse(BODY_ID).unwrap();
    let sealed = seal_chapter(pinned, body.clone(), BODY_TEXT, kek).unwrap();
    let object = registry.reserve_pending(&sealed, kek, STORE).await.unwrap();
    let receipt = upload_and_verify(store, &object, &sealed.ciphertext)
        .await
        .unwrap();
    registry.mark_ready(&receipt).await.unwrap();
    let ring = ContentKeyring::v1_only(kek.clone());
    let assets = PgPaidAssets::new(fixture.catalog.pool());
    for (ordinal, id) in [(1, FIRST_IMAGE), (2, SECOND_IMAGE)] {
        let asset = ObjectId::parse(id).unwrap();
        let image = seal_asset(
            pinned,
            asset.clone(),
            &hex::decode(PNG).unwrap(),
            "image/png",
            kek,
        )
        .unwrap();
        let object = registry
            .reserve_pending_asset(&image, &ring, STORE)
            .await
            .unwrap();
        let receipt = upload_and_verify(store, &object, &image.ciphertext)
            .await
            .unwrap();
        registry.mark_ready(&receipt).await.unwrap();
        assets
            .attach_prepared(fixture.owner, pinned, ordinal, "image/png", &asset)
            .await
            .unwrap();
    }
    fixture
        .books
        .attach_verified_and_publish_bodyless(
            fixture.owner,
            fixture.book,
            pinned,
            &body,
            PaidPublication::Publish {
                expected_current: None,
            },
            BODY_TEXT,
        )
        .await
        .unwrap();
    pinned
}

pub(super) async fn select_pack(
    fixture: &Fixture<'_>,
    (_, store, kek, packs): Storage<'_>,
    pinned: ChapterVersionRef,
) -> EncryptedPackMember {
    let publisher = PgPaidAuthorPublisher::new(
        PgCatalog::connect(fixture.url).await.unwrap(),
        store.clone(),
        Arc::new(ContentKeyring::v1_only(kek.clone())),
        STORE.to_owned(),
    )
    .unwrap();
    let entry = save_chapter(SaveChapterRequest {
        book_id: fixture.book as u64,
        chapter_id: None,
        number: 2,
        expected_revision: 0,
        title: "Neighboring PACK frame",
        body: "Neighboring immutable ciphertext",
        access: "paid",
        price_amount: 175,
        command_key: &generate_session_token(),
    })
    .unwrap();
    publisher
        .publish_bodyless(fixture.owner, &entry)
        .await
        .unwrap();
    let chapter = scalar(
        fixture.url,
        &format!(
            "SELECT id FROM chapters WHERE book_id={} AND chapter_no=2",
            fixture.book
        ),
    );
    let version = scalar(
        fixture.url,
        &format!("SELECT version_id FROM chapter_publications WHERE chapter_id={chapter}"),
    );
    let second = ChapterVersionRef {
        chapter_id: PositiveId::new(chapter).unwrap(),
        version_id: PositiveId::new(version).unwrap(),
    };
    let mut sources = Vec::new();
    // Put the illustrated chapter at a nonzero offset.
    for version in [second, pinned] {
        let encrypted = fixture
            .books
            .encrypted_chapter(version)
            .await
            .unwrap()
            .unwrap();
        let bytes = store.get_verified(&encrypted.object).await.unwrap();
        sources.push((
            EncryptedPackMember {
                pinned: version,
                object: encrypted.object,
            },
            bytes,
        ));
    }
    let member = sources[1].0.clone();
    let pack = ObjectId::parse(PACK_ID).unwrap();
    let prepared = prepare_encrypted_pack(STORE, &pack, &sources).unwrap();
    let proof = packs.upload_and_verify(&prepared).await.unwrap();
    let selections = PgEncryptedPackCatalog::new(fixture.catalog.pool());
    selections.record_candidate(&proof).await.unwrap();
    assert!(selections
        .compare_and_select(&member, STORE, 0, Some(&pack))
        .await
        .unwrap());
    member
}

