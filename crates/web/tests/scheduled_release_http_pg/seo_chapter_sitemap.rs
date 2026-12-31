//! AUTH-READ: sitemap preparation and SSR must share live verified evidence.
use super::{
    guest_prefix_outbox::{fixture, publish},
    pg,
};
use tor_books::repositories::postgres::PgAuthoring;
use tor_reading::repositories::PgReader;
use tor_search::{
    domain::{seo::SeoMode, seo_urls::TrustedSeoOrigin},
    PgSearch,
};
use tor_web::seo_http::{
    chapter_delivery::prepare_pg, chapter_page::prepare_page, chapter_sitemap::ChapterSitemap,
};

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn auth_read_chapter_sitemap_uses_live_generation_evidence() {
    let (url, catalog, owner, book) = fixture().await;
    let pool = catalog.pool();
    let author = PgAuthoring::new(pool.clone());
    let search = PgSearch::new(pool.clone());
    let reader = PgReader::new(pool);
    let saved = publish(&author, owner, book, 1, 'm', "Exact SEO chapter.").await;
    let generation = saved.chapter_id;
    let id = u64::try_from(generation).unwrap();
    let bucket = u32::try_from((id - 1) / 10_000).unwrap();
    let origin = TrustedSeoOrigin::from_config("https://pandaolate.ru").unwrap();
    let sitemap =
        ChapterSitemap::new(SeoMode::Public, true, true, origin.clone(), generation).unwrap();
    let path = format!("/reader/{id}");
    let shard_url = format!("/sitemaps/chapters/{bucket}</loc>");
    let proof = prepare_pg(&search, &reader, id).await.unwrap().unwrap();
    let page = prepare_page(&proof, SeoMode::Public, &origin, &path).unwrap();
    let canonical = format!("<loc>{}</loc>", page.canonical_url());

    let index = sitemap.prepare_index(&search, 1).await.unwrap();
    assert!(index.contains("/sitemaps/books/0</loc>"));
    assert!(!index.contains("/sitemaps/chapters/"));
    let xml = sitemap.prepare_shard(&search, bucket).await.unwrap();
    assert!(!xml.contains(&canonical));

    assert!(page.persist_evidence(&search, generation).await.unwrap());
    // Set deterministic historical dates in this disposable fixture. They
    // are not backfilled in production and must not follow evidence age.
    pg(
        &url,
        &format!(
            "UPDATE chapters SET reader_released_at=NULL WHERE id={id};
             UPDATE chapters SET seo_reader_changed_at='2020-01-01T00:00:00Z' WHERE id={id};
             UPDATE books SET seo_reader_changed_at='2020-01-02T00:00:00Z' WHERE id={book};
             UPDATE chapter_publications SET seo_content_changed_at='2020-01-03T00:00:00Z'
             WHERE chapter_id={id}"
        ),
    );
    let index = sitemap.prepare_index(&search, 1).await.unwrap();
    assert!(index.contains(&shard_url));
    let xml = sitemap.prepare_shard(&search, bucket).await.unwrap();
    assert_eq!(xml.matches("<loc>").count(), 1);
    assert!(xml.contains(&canonical));
    assert!(xml.contains("<lastmod>2020-01-03T00:00:00Z</lastmod>"));
    assert!(page.persist_evidence(&search, generation).await.unwrap());
    assert_eq!(sitemap.prepare_shard(&search, bucket).await.unwrap(), xml);
    pg(
        &url,
        &format!(
            "UPDATE chapter_publications SET published_at=now(),version_id=version_id
             WHERE chapter_id={id};
             UPDATE chapters SET title=title WHERE id={id}"
        ),
    );
    assert_eq!(sitemap.prepare_shard(&search, bucket).await.unwrap(), xml);
    // Unknown historic timestamps are omitted even when a verified URL is live.
    pg(
        &url,
        &format!(
            "UPDATE chapter_publications SET seo_content_changed_at=NULL
             WHERE chapter_id={id}"
        ),
    );
    let unknown = sitemap.prepare_shard(&search, bucket).await.unwrap();
    assert!(unknown.contains(&canonical));
    assert!(!unknown.contains("<lastmod>"));
    pg(
        &url,
        &format!(
            "UPDATE chapter_publications SET seo_content_changed_at='2020-01-03T00:00:00Z'
             WHERE chapter_id={id};
             UPDATE chapters SET title='Changed SEO chapter title' WHERE id={id}"
        ),
    );
    let changed = sitemap.prepare_shard(&search, bucket).await.unwrap();
    assert!(changed.contains(&canonical));
    assert!(changed.contains("<lastmod>"));
    assert!(!changed.contains("<lastmod>2020-01-03T00:00:00Z</lastmod>"));
    assert!(sitemap.prepare_shard(&search, 10_000).await.is_err());
    let session = search.with_session_digest(Some([1; 32]));
    assert!(sitemap.prepare_index(&session, 1).await.is_err());
    assert!(sitemap.prepare_shard(&session, bucket).await.is_err());

    let next = ChapterSitemap::new(SeoMode::Public, true, true, origin, generation + 1).unwrap();
    let xml = next.prepare_shard(&search, bucket).await.unwrap();
    assert!(!xml.contains(&canonical));

    pg(
        &url,
        &format!(
            "UPDATE seo_chapter_delivery_evidence SET verified_at=now()-interval '8 days'
             WHERE render_generation={generation} AND chapter_id={id}"
        ),
    );
    let index = sitemap.prepare_index(&search, 1).await.unwrap();
    assert!(!index.contains("/sitemaps/chapters/"));
    let xml = sitemap.prepare_shard(&search, bucket).await.unwrap();
    assert!(!xml.contains(&canonical));

    assert!(page.persist_evidence(&search, generation).await.unwrap());
    pg(
        &url,
        &format!(
            "UPDATE books SET guest_policy_revision=2 WHERE id={book};
             UPDATE chapters SET admin_hold=TRUE WHERE id={id};
             UPDATE outbox_events SET dead_at=clock_timestamp()
             WHERE event_type='GuestPrefixPrepare' AND aggregate_id={id}
               AND delivered_at IS NULL AND dead_at IS NULL"
        ),
    );
    let index = sitemap.prepare_index(&search, 1).await.unwrap();
    assert!(!index.contains("/sitemaps/chapters/"));
    let xml = sitemap.prepare_shard(&search, bucket).await.unwrap();
    assert!(!xml.contains(&canonical));
    pg(
        &url,
        &format!("DELETE FROM seo_chapter_delivery_evidence WHERE render_generation={generation}"),
    );
}
