//! Read-only B snapshot over real released SINGLE/PACK; no tariff command.
use super::*;
use tor_books::repositories::paid_storage::TariffCandidate;

fn identity(url: &str, member: &EncryptedPackMember) -> (i64, i64) {
    let chapter = member.pinned.chapter_id.get();
    let book = scalar(
        url,
        &format!("SELECT book_id FROM chapters WHERE id={chapter}"),
    );
    let owner = scalar(
        url,
        &format!("SELECT owner_user_id FROM books WHERE id={book}"),
    );
    (book, owner)
}

pub(super) async fn single(url: &str, member: &EncryptedPackMember) -> TariffCandidate {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let books = PgPaidStorage::new(catalog.pool().clone());
    let (book, owner) = identity(url, member);
    let load = || books.inspect_owned_tariff_candidate(owner, book, member.pinned);
    let before = load().await.unwrap().unwrap();
    assert_eq!(before.pinned, member.pinned);
    assert_eq!(before.price_amount, 0);
    assert_eq!(before.object_id, member.object.object_id);
    assert_eq!(before.ciphertext_sha256, member.object.sha256_ciphertext);
    assert_eq!(before.placement_generation, 4);
    assert!(before.pack_id.is_none());
    assert!(books
        .inspect_owned_tariff_candidate(owner + 1, book, member.pinned)
        .await
        .unwrap()
        .is_none());
    let stale = ChapterVersionRef {
        version_id: PositiveId::new(member.pinned.version_id.get() + 1).unwrap(),
        ..member.pinned
    };
    assert!(books
        .inspect_owned_tariff_candidate(owner, book, stale)
        .await
        .unwrap()
        .is_none());
    assert_eq!(load().await.unwrap().unwrap(), before);
    before
}

pub(super) async fn selected(
    url: &str,
    member: &EncryptedPackMember,
    pack_id: &ObjectId,
    mut single: TariffCandidate,
) {
    let catalog = PgCatalog::connect(url).await.unwrap();
    let books = PgPaidStorage::new(catalog.pool().clone());
    let (book, owner) = identity(url, member);
    let load = || books.inspect_owned_tariff_candidate(owner, book, member.pinned);
    let selected = load().await.unwrap().unwrap();
    single.placement_generation = 5;
    single.pack_id = Some(pack_id.clone());
    assert_eq!(selected, single);

    // Tariff-neutral snapshot: a disposable raw SQL fixture (NOT the future
    // production transition) changes only the tariff and optimistic revision.
    let chapter = member.pinned.chapter_id.get();
    pg(
        url,
        &format!("UPDATE chapters SET access_level='paid',price_amount=175,edit_revision=edit_revision+1 WHERE id={chapter}"),
    );
    let mut paid = selected;
    paid.price_amount = 175;
    paid.chapter_revision += 1;
    assert_eq!(load().await.unwrap().unwrap(), paid);
    pg(
        url,
        &format!("UPDATE chapters SET access_level='free',price_amount=0,edit_revision=edit_revision+1 WHERE id={chapter}"),
    );
    paid.price_amount = 0;
    paid.chapter_revision += 1;
    assert_eq!(load().await.unwrap().unwrap(), paid);
    assert_eq!(
        scalar(
            url,
            &format!("SELECT count(*) FROM chapter_versions WHERE chapter_id={chapter}")
        ),
        1
    );
    println!("DROP_U_TARIFF_CANDIDATE_OK");
}
