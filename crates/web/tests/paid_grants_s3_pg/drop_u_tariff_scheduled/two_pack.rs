//! Preserve the accepted independent two-chapter PACK occurrence.
use super::*;
use tor_contracts::paid_delivery::ChapterVersionPort;
use tor_storage::services::encrypted_pack::prepare_encrypted_pack;

pub(super) async fn verify(
    url: &str,
    (owner, session): (i64, &str),
    (store, kek, packs): (&S3PrivateStore, &Arc<ContentKek>, &S3EncryptedPackStore),
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let pool = catalog.pool();
    let book = scalar(
        url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:drop-u-scheduled-tariff:pack','ru','Scheduled tariff witness','public',{owner},'basic') RETURNING id"
        ),
    );
    let reads = Arc::new(AtomicUsize::new(0));
    let failed_reads = Arc::new(AtomicUsize::new(0));
    let single_reads = Arc::new(AtomicUsize::new(0));
    let storage = (store, kek, packs);
    let fixture = Fixture {
        url,
        book,
        owner,
        books: PgPaidStorage::new(pool),
        source: pack_source(&catalog, storage, &reads, &single_reads, false),
        failed: pack_source(&catalog, storage, &failed_reads, &single_reads, true),
        catalog,
        reads,
        failed_reads,
    };
    let stale = publish(&fixture, store, kek, 1).await;
    let second = publish(&fixture, store, kek, 2).await;
    select_pack(&fixture, store, packs, [&stale, &second]).await;
    let first = fixture.candidate(stale.pinned).await;
    let second = fixture.candidate(second.pinned).await;
    assert_eq!(first.placement_generation, 1);
    assert_eq!(second.placement_generation, 1);
    assert!(first.pack_id.is_some());
    assert_eq!(first.pack_id, second.pack_id);
    let claim = prepare_book(url, &fixture.catalog, book, session, 2).await;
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
    verify_occurrence(&fixture, &claim, &first, &second).await;
    assert_eq!(single_reads.load(Ordering::SeqCst), 0);
    println!("DROP_U_TARIFF_SCHEDULED_TWO_CHAPTER_PACK_OK");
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
