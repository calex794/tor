//! Real selected G delivery and F evidence through tariff and selector changes.
use super::*;
use tor_books::repositories::paid_storage::ManualTariffChange;
use tor_reading::repositories::PgReader;
use tor_search::{
    domain::{seo::SeoMode, seo_urls::TrustedSeoOrigin},
    PgSearch,
};
use tor_web::{
    paid_author_publish::switch_verified_manual_tariff,
    seo_http::{
        chapter_delivery::prepare_with_encrypted_source, chapter_page::prepare_page,
        chapter_sitemap::ChapterSitemap,
    },
};

pub(super) async fn verify(
    url: &str,
    member: &EncryptedPackMember,
    pack_id: &ObjectId,
    source: &PgSelectedChapterSource<S3PrivateStore>,
    selections: &PgEncryptedPackCatalog,
) {
    let chapter = member.pinned.chapter_id.get();
    let version = u64::try_from(member.pinned.version_id.get()).unwrap();
    let book = scalar(
        url,
        &format!("SELECT book_id FROM chapters WHERE id={chapter}"),
    );
    let owner = scalar(
        url,
        &format!("SELECT owner_user_id FROM books WHERE id={book}"),
    );
    let catalog = PgCatalog::connect(url).await.unwrap();
    let pool = catalog.pool();
    let books = PgPaidStorage::new(pool.clone());
    let search = PgSearch::new(pool.clone());
    let reader = PgReader::new(pool.clone());
    let authority = PgFreeS3Ref::new(pool);
    let id = u64::try_from(chapter).unwrap();
    let generation = i64::MAX - 4;
    let bucket = u32::try_from((id - 1) / 10_000).unwrap();
    let origin = TrustedSeoOrigin::from_config("https://pandaolate.ru").unwrap();
    let sitemap =
        ChapterSitemap::new(SeoMode::Public, true, true, origin.clone(), generation).unwrap();
    let path = format!("/reader/{id}");
    let canonical = format!("<loc>https://pandaolate.ru{path}</loc>");
    pg(
        url,
        &format!(
            "UPDATE books SET seo_index_owner='pandaolate' WHERE id={book};
             DELETE FROM seo_chapter_delivery_evidence WHERE render_generation={generation}"
        ),
    );
    let prepare = || prepare_with_encrypted_source(&search, &reader, id, (&authority, source));
    let shard = || sitemap.prepare_shard(&search, bucket);
    let load = || books.inspect_owned_tariff_candidate(owner, book, member.pinned);
    let body = "PACK catalog member 1 😀";
    let initial = load().await.unwrap().unwrap();
    assert_eq!(initial.price_amount, 0);
    assert!(initial.pack_id.is_none());
    assert!(!shard().await.unwrap().contains(&canonical));
    let proof = prepare().await.unwrap().unwrap();
    assert_eq!(proof.candidate().version_id, version);
    assert_eq!(proof.chapter().body_markdown, body);
    let page = prepare_page(&proof, SeoMode::Public, &origin, &path).unwrap();
    assert!(page.persist_evidence(&search, generation).await.unwrap());
    assert!(shard().await.unwrap().contains(&canonical));

    let placement = initial.placement_generation;
    assert!(selections
        .compare_and_select(member, STORE, placement, Some(pack_id))
        .await
        .unwrap());
    assert!(!shard().await.unwrap().contains(&canonical));
    assert!(!page.persist_evidence(&search, generation).await.unwrap());
    let packed = load().await.unwrap().unwrap();
    assert_eq!(packed.object_id, initial.object_id);
    assert_eq!(packed.pinned, initial.pinned);
    assert_eq!(packed.placement_generation, placement + 1);
    let proof = prepare().await.unwrap().unwrap();
    assert_eq!(proof.chapter().body_markdown, body);
    let page = prepare_page(&proof, SeoMode::Public, &origin, &path).unwrap();
    assert!(page.persist_evidence(&search, generation).await.unwrap());
    assert!(shard().await.unwrap().contains(&canonical));

    let close_key = generate_session_token();
    let close = ManualTariffChange {
        actor: owner,
        book,
        expected: &packed,
        new_price: 175,
        command_key: &close_key,
    };
    switch_verified_manual_tariff(&books, source, close)
        .await
        .unwrap();
    assert!(prepare().await.unwrap().is_none());
    assert!(!shard().await.unwrap().contains(&canonical));
    assert!(!page.persist_evidence(&search, generation).await.unwrap());
    let paid = load().await.unwrap().unwrap();
    let open_key = generate_session_token();
    let open = ManualTariffChange {
        expected: &paid,
        new_price: 0,
        command_key: &open_key,
        ..close
    };
    switch_verified_manual_tariff(&books, source, open)
        .await
        .unwrap();
    let mut same = packed;
    same.chapter_revision += 2;
    assert_eq!(load().await.unwrap().unwrap(), same);
    assert!(!shard().await.unwrap().contains(&canonical));
    assert!(!page.persist_evidence(&search, generation).await.unwrap());
    let proof = prepare().await.unwrap().unwrap();
    assert_eq!(proof.chapter().body_markdown, body);
    let page = prepare_page(&proof, SeoMode::Public, &origin, &path).unwrap();
    assert!(page.persist_evidence(&search, generation).await.unwrap());
    assert!(shard().await.unwrap().contains(&canonical));

    // ABA: the same ciphertext and PACK return, but never the old evidence.
    assert!(selections
        .compare_and_select(member, STORE, placement + 1, None)
        .await
        .unwrap());
    assert!(!shard().await.unwrap().contains(&canonical));
    assert!(selections
        .compare_and_select(member, STORE, placement + 2, Some(pack_id))
        .await
        .unwrap());
    assert!(!shard().await.unwrap().contains(&canonical));
    assert!(!page.persist_evidence(&search, generation).await.unwrap());
    let proof = prepare().await.unwrap().unwrap();
    assert_eq!(proof.chapter().body_markdown, body);
    let page = prepare_page(&proof, SeoMode::Public, &origin, &path).unwrap();
    assert!(page.persist_evidence(&search, generation).await.unwrap());
    assert!(shard().await.unwrap().contains(&canonical));
    assert!(selections
        .compare_and_select(member, STORE, placement + 3, None)
        .await
        .unwrap());
    assert!(!shard().await.unwrap().contains(&canonical));
    assert!(!page.persist_evidence(&search, generation).await.unwrap());
    let proof = prepare().await.unwrap().unwrap();
    assert_eq!(proof.candidate().version_id, version);
    assert_eq!(proof.chapter().body_markdown, body);
    let page = prepare_page(&proof, SeoMode::Public, &origin, &path).unwrap();
    assert!(page.persist_evidence(&search, generation).await.unwrap());
    assert!(shard().await.unwrap().contains(&canonical));
    pg(
        url,
        &format!("DELETE FROM seo_chapter_delivery_evidence WHERE render_generation={generation}"),
    );
    println!("DROP_U_TARIFF_SEO_SELECTION_OK");
}
