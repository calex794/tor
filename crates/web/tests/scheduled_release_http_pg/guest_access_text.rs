//! Verify existing open reads and hard denials with the rollout fence closed.
use super::{
    guest_prefix_outbox::{fixture, publish},
    pg,
};
use tor_books::repositories::{
    guest_prefix::{GuestPrefixPreparation, GuestPrefixTarget, PgGuestPrefix},
    postgres::PgAuthoring,
};
use tor_discussions::repositories::public_chapter_comments::{
    CreateResult, NewAnchor, NewChapterComment, PgPublicChapterComments,
};
use tor_reading::repositories::PgReader;
use tor_search::{
    domain::{seo::SeoMode, seo_urls::TrustedSeoOrigin},
    repositories::seo_chapter_evidence::SeoEvidenceWindow,
    PgSearch,
};
use tor_web::seo_http::{
    chapter_delivery::prepare_pg,
    chapter_page::prepare_page,
    chapter_refresh::{refresh_pg, RefreshOutcome},
};

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn auth_read_pg_text_gate_preserves_open_read_and_never_uses_prefix_as_full() {
    let (url, catalog, owner, book) = fixture().await;
    let pool = catalog.pool();
    let author = PgAuthoring::new(pool.clone());
    let prefix = PgGuestPrefix::new(pool.clone());
    let search = PgSearch::new(pool.clone());
    let reader = PgReader::new(pool);
    let source = format!("Visible beginning. {} PRIVATE_TAIL", "слово ".repeat(100));
    let saved = publish(&author, owner, book, 11, 'a', &source).await;
    assert_eq!(
        prefix
            .prepare_current(
                GuestPrefixTarget {
                    book_id: book,
                    chapter_id: saved.chapter_id,
                    version_id: saved.version_id,
                    policy_revision: 1,
                },
                &source,
            )
            .await,
        Ok(GuestPrefixPreparation::Stored)
    );
    let id = u64::try_from(saved.chapter_id).unwrap();
    let (full, requires_same_origin) = reader
        .public_chapter_with_transport_for_session(id, None)
        .await
        .unwrap()
        .unwrap();
    assert!(!requires_same_origin);
    assert_eq!(full.version_id, u64::try_from(saved.version_id).unwrap());
    assert_eq!(full.body_markdown, source);
    assert!(full.body_markdown.contains("PRIVATE_TAIL"));
    let proof = prepare_pg(&search, &reader, id).await.unwrap().unwrap();
    assert_eq!(proof.candidate().version_id, full.version_id);
    assert_eq!(proof.candidate().policy_revision, 1);
    assert_eq!(proof.chapter().body_markdown, source);
    let origin = TrustedSeoOrigin::from_config("https://pandaolate.ru").unwrap();
    let path = format!("/reader/{id}");
    for mode in [SeoMode::Disabled, SeoMode::Pilot] {
        assert!(prepare_page(&proof, mode, &origin, &path).is_none());
    }
    for target in [
        format!("/reader/0{id}"),
        format!("/read/{id}"),
        format!("{path}?comment=ok"),
        format!("{path}?"),
    ] {
        assert!(prepare_page(&proof, SeoMode::Public, &origin, &target).is_none());
    }
    let page = prepare_page(&proof, SeoMode::Public, &origin, &path).unwrap();
    assert_eq!(page.identity(), proof.candidate());
    let generation = saved.chapter_id;
    let bucket = u32::try_from((id - 1) / 10_000).unwrap();
    assert!(search
        .seo_verified_chapters_in_bucket(generation, bucket)
        .await
        .unwrap()
        .is_empty());
    let window = SeoEvidenceWindow {
        render_generation: generation,
        after: id - 1,
        through: id,
    };
    assert!(search.seo_evidence_high_water().await.unwrap() >= id);
    assert_eq!(
        search
            .seo_evidence_refresh_scan(window)
            .await
            .unwrap()
            .chapter_id,
        Some(id)
    );
    assert!(
        refresh_pg(&search, &reader, SeoMode::Disabled, &origin, window)
            .await
            .is_err()
    );
    let step = refresh_pg(&search, &reader, SeoMode::Public, &origin, window)
        .await
        .unwrap();
    assert_eq!(step.scan.next_after, id);
    assert_eq!(step.outcome, RefreshOutcome::Stored);
    let step = refresh_pg(&search, &reader, SeoMode::Public, &origin, window)
        .await
        .unwrap();
    assert_eq!(step.scan.next_after, id);
    assert_eq!(step.outcome, RefreshOutcome::NoCandidate);
    assert!(page.persist_evidence(&search, generation).await.unwrap());
    assert_eq!(
        search
            .seo_verified_chapters_in_bucket(generation, bucket)
            .await
            .unwrap(),
        vec![proof.candidate()]
    );
    assert!(!search
        .seo_verified_chapters_in_bucket(generation + 1, bucket)
        .await
        .unwrap()
        .contains(&proof.candidate()));
    pg(
        &url,
        &format!(
            "UPDATE seo_chapter_delivery_evidence SET verified_at=now()-interval '8 days'
             WHERE render_generation={generation} AND chapter_id={id}"
        ),
    );
    assert!(search
        .seo_verified_chapters_in_bucket(generation, bucket)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        search
            .seo_evidence_refresh_scan(window)
            .await
            .unwrap()
            .chapter_id,
        Some(id)
    );
    let canonical = format!("https://pandaolate.ru{path}");
    assert_eq!(page.canonical_url(), canonical.as_str());
    // Change the revision without changing the exact edition bytes.
    // Previously prepared SSR cannot refresh stale evidence.
    pg(
        &url,
        &format!("UPDATE books SET guest_policy_revision=2 WHERE id={book}"),
    );
    assert!(!page.persist_evidence(&search, generation).await.unwrap());
    assert!(search
        .seo_verified_chapters_in_bucket(generation, bucket)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        refresh_pg(&search, &reader, SeoMode::Public, &origin, window)
            .await
            .unwrap()
            .outcome,
        RefreshOutcome::Stored
    );
    let fresh = prepare_pg(&search, &reader, id).await.unwrap().unwrap();
    let page = prepare_page(&fresh, SeoMode::Public, &origin, &path).unwrap();
    assert!(page.persist_evidence(&search, generation).await.unwrap());
    assert_eq!(
        search
            .seo_verified_chapters_in_bucket(generation, bucket)
            .await
            .unwrap(),
        vec![fresh.candidate()]
    );
    let response = page.into_response();
    assert_eq!(response.headers()["x-robots-tag"], "index,follow");
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert_eq!(response.headers()["vary"], "Cookie");
    assert!(!response.headers().contains_key("set-cookie"));
    let html = axum::body::to_bytes(response.into_body(), 2_000_000)
        .await
        .unwrap();
    let html = std::str::from_utf8(&html).unwrap();
    assert!(html.contains("PRIVATE_TAIL"));
    assert!(!html.contains("data-free-s3-chapter="));
    assert_eq!(html.matches("name=\"robots\"").count(), 1);
    assert_eq!(html.matches("rel=\"canonical\"").count(), 1);
    assert!(html.contains(&format!("href=\"{canonical}\"")));
    assert_eq!(reader.guest_chapter_excerpt(id, None).await.unwrap(), None);

    // Existing direct FREE reads survive unlisting. A separate site hold
    // revokes them; policy preparation must not silently change that contract.
    pg(
        &url,
        &format!("UPDATE books SET lifecycle_status='pending_deletion' WHERE id={book}"),
    );
    let unlisted = reader
        .public_chapter_for_session(id, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(unlisted.body_markdown, source);
    assert!(prepare_pg(&search, &reader, id).await.unwrap().is_none());
    assert_eq!(
        refresh_pg(&search, &reader, SeoMode::Public, &origin, window)
            .await
            .unwrap()
            .outcome,
        RefreshOutcome::NoCandidate
    );
    assert!(search
        .seo_verified_chapters_in_bucket(generation, bucket)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(reader.guest_chapter_excerpt(id, None).await.unwrap(), None);

    // A held chapter is neither a guest excerpt nor a full-body read.
    pg(
        &url,
        &format!(
            "UPDATE chapters SET admin_hold=TRUE WHERE id={};
             UPDATE outbox_events SET dead_at=clock_timestamp()
             WHERE event_type='GuestPrefixPrepare' AND aggregate_id={}
               AND delivered_at IS NULL AND dead_at IS NULL",
            saved.chapter_id, saved.chapter_id
        ),
    );
    assert_eq!(
        reader.public_chapter_for_session(id, None).await.unwrap(),
        None
    );
    assert_eq!(reader.guest_chapter_excerpt(id, None).await.unwrap(), None);
    assert_eq!(reader.guest_chapter_excerpt(0, None).await.unwrap(), None);
    assert!(prepare_pg(&search, &reader, id).await.unwrap().is_none());
    pg(
        &url,
        &format!("DELETE FROM seo_chapter_delivery_evidence WHERE chapter_id={id}"),
    );
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn auth_read_comment_pages_preserve_exact_free_edition_and_hard_denials() {
    let (url, catalog, owner, book) = fixture().await;
    let author = PgAuthoring::new(catalog.pool().clone());
    let comments = PgPublicChapterComments::new(catalog.pool().clone());
    let saved = publish(&author, owner, book, 11, 'c', "Exact visible beginning.").await;
    let chapter = saved.chapter_id;
    let version = saved.version_id;
    let marker = "A quote comment on this exact edition";
    let key = "c".repeat(43);
    let result = comments
        .create_free(
            owner,
            NewChapterComment {
                chapter_id: chapter,
                version_id: version,
                body: marker,
                command_key: &key,
                payload_hash: &[7; 32],
                parent_id: None,
                anchor: Some(NewAnchor {
                    block_index: 1,
                    start_utf16: 0,
                    end_utf16: 5,
                    quote: "Exact",
                }),
            },
        )
        .await;
    assert!(matches!(result, CreateResult::Created(_)));
    let page = comments
        .list_free(chapter, version, None, 25)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].body, marker);
    assert_eq!(page.items[0].anchor.as_ref().unwrap().end_utf16, 5);
    assert!(comments
        .list_free(chapter, version + 1, None, 25)
        .await
        .unwrap()
        .is_none());

    pg(
        &url,
        &format!(
            "UPDATE chapters SET admin_hold=TRUE WHERE id={chapter};
             UPDATE outbox_events SET dead_at=clock_timestamp()
             WHERE event_type='GuestPrefixPrepare' AND aggregate_id={chapter}
               AND delivered_at IS NULL AND dead_at IS NULL"
        ),
    );
    assert!(comments
        .list_free(chapter, version, None, 25)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn auth_read_seo_evidence_pruning_is_bounded_and_preserves_fresh_delivery() {
    let (url, catalog, owner, book) = fixture().await;
    let pool = catalog.pool();
    let author = PgAuthoring::new(pool.clone());
    let search = PgSearch::new(pool.clone());
    let reader = PgReader::new(pool);
    let saved = publish(&author, owner, book, 1, 'p', "Fresh SEO evidence.").await;
    let generation = saved.chapter_id;
    let id = u64::try_from(generation).unwrap();
    let origin = TrustedSeoOrigin::from_config("https://pandaolate.ru").unwrap();
    let proof = prepare_pg(&search, &reader, id).await.unwrap().unwrap();
    let path = format!("/reader/{id}");
    let page = prepare_page(&proof, SeoMode::Public, &origin, &path).unwrap();
    assert!(page.persist_evidence(&search, generation).await.unwrap());
    // Rebuildable evidence intentionally has no FK to retained content.
    // Seed 130 expired metadata rows older than ordinary test receipts.
    pg(
        &url,
        &format!(
            "INSERT INTO seo_chapter_delivery_evidence
             (render_generation,chapter_id,book_id,version_id,policy_revision,
              fact_sha256,body_sha256,body_bytes,verified_at)
             SELECT e.render_generation,e.chapter_id+n,e.book_id,e.version_id,
                    e.policy_revision,e.fact_sha256,e.body_sha256,e.body_bytes,
                    TIMESTAMPTZ '2000-01-01 00:00:00+00'
             FROM seo_chapter_delivery_evidence e CROSS JOIN generate_series(1,130) n
             WHERE e.render_generation={generation} AND e.chapter_id={id}"
        ),
    );
    let remaining = format!(
        "SELECT count(*) FROM seo_chapter_delivery_evidence
         WHERE render_generation={generation} AND chapter_id<>{id}"
    );
    assert_eq!(search.prune_expired_seo_evidence().await.unwrap(), 128);
    assert_eq!(pg(&url, &remaining), "2");
    let removed = search.prune_expired_seo_evidence().await.unwrap();
    assert!((2..=128).contains(&removed));
    assert_eq!(pg(&url, &remaining), "0");
    let bucket = u32::try_from((id - 1) / 10_000).unwrap();
    assert!(search
        .seo_verified_chapters_in_bucket(generation, bucket)
        .await
        .unwrap()
        .contains(&proof.candidate()));
    pg(
        &url,
        &format!(
            "DELETE FROM seo_chapter_delivery_evidence WHERE render_generation={generation};
             UPDATE chapters SET admin_hold=TRUE WHERE id={id};
             UPDATE outbox_events SET dead_at=clock_timestamp()
             WHERE event_type='GuestPrefixPrepare' AND aggregate_id={id}
               AND delivered_at IS NULL AND dead_at IS NULL"
        ),
    );
}
