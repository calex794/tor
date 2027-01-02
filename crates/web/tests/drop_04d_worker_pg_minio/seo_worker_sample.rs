//! Dedicated capacity tiers only. The transport cannot initiate a connection.
use super::{pg, support::insert_book, Fixture};
use std::time::Instant;
use tor_books::{
    repositories::postgres::PgAuthoring,
    services::authoring::{save_chapter, SaveChapterRequest},
};
use tor_reading::repositories::PgReader;
use tor_search::{
    domain::{
        indexnow::{IndexNowPath, IndexNowResponse, IndexNowScope},
        seo_urls::TrustedSeoOrigin,
    },
    services::indexnow::{dispatch_one, IndexNowTransport},
    PgSearch, SearchError,
};
use tor_web::seo_http::chapter_batch;

struct Transport(bool);

#[async_trait::async_trait]
impl IndexNowTransport for Transport {
    async fn submit(&self, paths: &[IndexNowPath]) -> Result<IndexNowResponse, SearchError> {
        assert_eq!(paths.len(), 32);
        assert!(paths.iter().all(|p| p.as_str().starts_with("/reader/")));
        if self.0 {
            Ok(IndexNowResponse::Accepted)
        } else {
            Err(SearchError::Unavailable)
        }
    }
}

pub(super) async fn check(f: &Fixture, ids: &[u64], real: i64, origin: &TrustedSeoOrigin) {
    assert_eq!(std::env::var("TOR_SEO_SCALE_DISPOSABLE").unwrap(), "1");
    assert_eq!(std::env::var("TOR_INDEXNOW_SEND_ENABLED").unwrap(), "0");
    assert!(f.url.ends_with("/tor_test") && ids.len() >= 200_000);
    let search = PgSearch::new(f.catalog.pool());
    let reader = PgReader::new(f.catalog.pool());
    let author = f.author();
    let generation = real - 1;
    let first = ids[0];
    let last = ids.last().unwrap();
    let book = insert_book(&f.url, f.actor, "SEO publication latency");
    pg(
        &f.url,
        &format!(
            "UPDATE books SET visibility='public',access_level='basic' WHERE id={book};
             INSERT INTO seo_chapter_sweep_checkpoint
                (render_generation,after_chapter_id,through_chapter_id,lease_epoch,
                 publication_at,publication_id)
             VALUES ({generation},{first}-1,{last},1,clock_timestamp(),
                     '00000000-0000-0000-0000-000000000000')"
        ),
    );
    let saved = PgAuthoring::new(f.catalog.pool())
        .create_published_free_chapter(
            f.actor,
            &save_chapter(SaveChapterRequest {
                book_id: book as u64,
                chapter_id: None,
                number: 1,
                expected_revision: 0,
                title: "SEO priority fixture",
                body: "A newly published chapter must not wait behind the imported catalogue.",
                access: "free",
                price_amount: 0,
                command_key: &"Q".repeat(43),
            })
            .unwrap(),
        )
        .await
        .unwrap();
    let started = Instant::now();
    let mut stored = 0;
    for cycle in 0..8 {
        let batch = chapter_batch::advance_pack(&search, &reader, origin, generation, &author)
            .await
            .unwrap()
            .unwrap();
        assert!(!batch.lease_lost && batch.retries == 0);
        if cycle == 0 {
            assert_eq!(batch.publications, 1);
            let latency = started.elapsed().as_micros();
            let id = saved.chapter_id;
            assert_eq!(
                pg(
                    &f.url,
                    &format!(
                        "SELECT count(*) FROM seo_chapter_delivery_evidence
                         WHERE render_generation={generation} AND chapter_id={id}"
                    )
                ),
                "1"
            );
            println!("SEO_NEW_PUBLICATION first_cycle_us={latency}");
        }
        stored += batch.stored;
        tokio::time::sleep(batch.next_delay).await;
    }
    assert!(stored >= 9);
    println!(
        "SEO_WORKER cycles=8 stored={stored} elapsed_us={}",
        started.elapsed().as_micros()
    );

    if std::env::var("TOR_SEO_MANAGED_SOAK").as_deref() == Ok("1") {
        assert_eq!(ids.len(), 200_000);
        super::seo_worker_soak::check(f, first, book, generation, origin).await;
    }

    let scope = IndexNowScope::new(true, Some(real), false).unwrap();
    for &id in &ids[1..=32] {
        assert!(search
            .indexnow_observe_verified_chapter(scope, id, true)
            .await
            .unwrap());
    }
    let failure = dispatch_one(&search, &Transport(false), scope)
        .await
        .unwrap();
    assert_eq!(failure.submitted, 32);
    let restart = PgSearch::new(f.catalog.pool());
    assert_eq!(
        restart.indexnow_diagnostics().await.unwrap().pending_capped,
        32
    );
    assert!(restart.indexnow_acquire_sender().await.unwrap().is_none());
    // Simulate elapsed backoff in the disposable single-test database only.
    pg(
        &f.url,
        "UPDATE seo_indexnow_sender SET next_attempt_at=now() WHERE singleton;
         UPDATE seo_indexnow_urls SET next_attempt_at=now() WHERE pending",
    );
    let started = Instant::now();
    let sent = dispatch_one(&restart, &Transport(true), scope)
        .await
        .unwrap();
    assert_eq!((sent.submitted, sent.settled), (32, 32));
    println!(
        "SEO_MOCK_INDEXNOW settled=32 elapsed_us={}",
        started.elapsed().as_micros()
    );
    assert_eq!(
        restart.indexnow_diagnostics().await.unwrap().pending_capped,
        0
    );
}
