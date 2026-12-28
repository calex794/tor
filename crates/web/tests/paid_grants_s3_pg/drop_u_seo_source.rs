//! Exact encrypted SINGLE SEO delivery and live evidence acceptance.
use super::*;
use tor_contracts::paid_delivery::VerifiedChapterSourcePort;
use tor_reading::repositories::PgReader;
use tor_search::{
    domain::{seo::SeoMode, seo_urls::TrustedSeoOrigin},
    repositories::seo_chapter_evidence::SeoEvidenceWindow,
    PgSearch,
};
use tor_web::seo_http::{
    chapter_delivery::{prepare_pg, prepare_with_encrypted_source},
    chapter_page::prepare_page,
    chapter_refresh::{refresh_with_encrypted_source, RefreshOutcome},
    chapter_sitemap::ChapterSitemap,
};

pub(super) async fn verify(
    url: &str,
    book: i64,
    pinned: ChapterVersionRef,
    authority: &PgFreeS3Ref,
    store: &dyn VerifiedChapterSourcePort,
    accounts: &PgAccounts,
) {
    let search = PgSearch::new(accounts.pool().clone());
    let reader = PgReader::new(accounts.pool().clone());
    let id = u64::try_from(pinned.chapter_id.get()).unwrap();
    let version = u64::try_from(pinned.version_id.get()).unwrap();
    let generation = i64::MAX - 3;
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
    let prepare = || prepare_with_encrypted_source(&search, &reader, id, (authority, store));
    let shard = || sitemap.prepare_shard(&search, bucket);
    assert!(prepare_pg(&search, &reader, id).await.unwrap().is_none());
    assert!(!shard().await.unwrap().contains(&canonical));
    let proof = prepare().await.unwrap().unwrap();
    assert_eq!(proof.candidate().version_id, version);
    assert_eq!(proof.chapter().body_markdown, TEXT_V2);
    let page = prepare_page(&proof, SeoMode::Public, &origin, &path).unwrap();
    assert!(page.persist_evidence(&search, generation).await.unwrap());
    assert!(shard().await.unwrap().contains(&canonical));
    assert_eq!(
        search
            .seo_max_verified_chapter_id(generation)
            .await
            .unwrap(),
        id
    );
    let response = page.into_response();
    assert_eq!(response.headers()["x-robots-tag"], "index,follow");
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body = html_body(response).await;
    for paragraph in TEXT_V2.split("\n\n") {
        assert!(body.contains(paragraph));
    }
    assert!(!body.contains("dek_b64u"));
    assert!(!body.contains("ciphertext_url"));
    assert!(!body.contains("data-free-s3-chapter="));
    let page = prepare_page(&proof, SeoMode::Public, &origin, &path).unwrap();
    // Revise the live book policy: old receipts cannot re-enter the map.
    pg(
        url,
        &format!("UPDATE books SET guest_policy_revision=guest_policy_revision+1 WHERE id={book}"),
    );
    assert!(!shard().await.unwrap().contains(&canonical));
    assert_eq!(
        search
            .seo_max_verified_chapter_id(generation)
            .await
            .unwrap(),
        0
    );
    assert!(!page.persist_evidence(&search, generation).await.unwrap());
    let window = SeoEvidenceWindow {
        render_generation: generation,
        after: id - 1,
        through: id,
    };
    let refresh = || {
        refresh_with_encrypted_source(
            &search,
            &reader,
            SeoMode::Public,
            &origin,
            window,
            (authority, store),
        )
    };
    let step = refresh().await.unwrap();
    assert_eq!(step.scan.chapter_id, Some(id));
    assert_eq!(step.scan.next_after, id);
    assert_eq!(step.outcome, RefreshOutcome::Stored);
    assert!(shard().await.unwrap().contains(&canonical));
    assert_eq!(
        refresh().await.unwrap().outcome,
        RefreshOutcome::NoCandidate
    );
    pg(
        url,
        &format!(
            "UPDATE chapters SET access_level='paid',price_amount=175,edit_revision=edit_revision+1
             WHERE id={id}"
        ),
    );
    assert!(prepare().await.unwrap().is_none());
    assert!(!shard().await.unwrap().contains(&canonical));
    pg(
        url,
        &format!(
            "UPDATE chapters SET access_level='free',price_amount=0,edit_revision=edit_revision+1
             WHERE id={id}"
        ),
    );
    // Returning to FREE cannot resurrect the receipt from before the
    // intervening tariff change, even though its ciphertext is unchanged.
    assert!(!shard().await.unwrap().contains(&canonical));
    pg(
        url,
        &format!("UPDATE books SET admin_hold=true WHERE id={book}"),
    );
    assert!(prepare().await.unwrap().is_none());
    assert!(!shard().await.unwrap().contains(&canonical));
    pg(
        url,
        &format!(
            "UPDATE books SET admin_hold=false WHERE id={book};
             DELETE FROM seo_chapter_delivery_evidence WHERE render_generation={generation}"
        ),
    );
    assert_eq!(
        prepare().await.unwrap().unwrap().chapter().body_markdown,
        TEXT_V2
    );
    println!("DROP_U_ENCRYPTED_SEO_EXACT_SSR_AND_LIVE_MAP_OK");
    println!("DROP_U_ENCRYPTED_SEO_REFRESH_WITHOUT_VISITOR_OK");
}
