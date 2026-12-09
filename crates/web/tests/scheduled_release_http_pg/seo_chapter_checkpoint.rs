//! Durable checkpoint and stale-worker regression on the disposable database.
use super::{
    guest_prefix_outbox::{fixture, publish},
    pg,
};
use tor_books::repositories::postgres::PgAuthoring;
use tor_reading::repositories::PgReader;
use tor_search::{
    domain::{seo::SeoMode, seo_urls::TrustedSeoOrigin},
    repositories::seo_chapter_evidence::SeoEvidenceScan,
    PgSearch,
};
use tor_web::seo_http::{
    chapter_checkpoint::{advance_pg, SweepOutcome},
    chapter_refresh::RefreshOutcome,
};

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn auth_read_seo_sweep_recovers_and_fences_old_workers() {
    let (url, catalog, owner, book) = fixture().await;
    let pool = catalog.pool();
    let author = PgAuthoring::new(pool.clone());
    let search = PgSearch::new(pool.clone());
    let restarted = PgSearch::new(pool.clone());
    let reader = PgReader::new(pool);
    let saved = publish(&author, owner, book, 1, 's', "Exact SEO chapter.").await;
    let generation = saved.chapter_id;
    let id = u64::try_from(generation).unwrap();
    let origin = TrustedSeoOrigin::from_config("https://pandaolate.ru").unwrap();
    assert!(
        advance_pg(&search, &reader, SeoMode::Disabled, &origin, generation)
            .await
            .is_err()
    );
    pg(
        &url,
        &format!(
            "INSERT INTO seo_chapter_sweep_checkpoint
                 (render_generation,after_chapter_id,through_chapter_id,lease_epoch)
             VALUES ({generation},{id}-1,{id},1)"
        ),
    );
    let (first, other) = tokio::join!(
        search.claim_seo_sweep(generation),
        restarted.claim_seo_sweep(generation)
    );
    let (first, other) = (first.unwrap(), other.unwrap());
    let old = match (first, other) {
        (Some(lease), None) | (None, Some(lease)) => lease,
        _ => panic!("exactly one worker must own the step"),
    };
    assert_eq!(old.window().after, id - 1);
    assert_eq!(old.window().through, id);
    let scan = SeoEvidenceScan {
        next_after: id,
        chapter_id: Some(id),
    };
    pg(
        &url,
        &format!(
            "UPDATE seo_chapter_sweep_checkpoint
             SET lease_until=clock_timestamp()-interval '1 second'
             WHERE render_generation={generation}"
        ),
    );
    let fresh = restarted
        .claim_seo_sweep(generation)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fresh.window(), old.window());
    assert!(!search.settle_seo_sweep(old, scan).await.unwrap());
    assert!(restarted
        .settle_seo_sweep(
            fresh,
            SeoEvidenceScan {
                next_after: id + 1,
                chapter_id: None,
            },
        )
        .await
        .is_err());
    // Simulate cancellation again; the actual runner must resume and
    // persist a real canonical delivery before advancing the cursor.
    pg(
        &url,
        &format!(
            "UPDATE seo_chapter_sweep_checkpoint
             SET lease_until=clock_timestamp()-interval '1 second'
             WHERE render_generation={generation}"
        ),
    );
    let result = advance_pg(&restarted, &reader, SeoMode::Public, &origin, generation)
        .await
        .unwrap();
    let SweepOutcome::Advanced(step) = result else {
        panic!("expired lease must resume");
    };
    assert_eq!(step.scan, scan);
    assert_eq!(step.outcome, RefreshOutcome::Stored);
    assert!(!restarted.settle_seo_sweep(fresh, scan).await.unwrap());
    assert!(restarted
        .claim_seo_sweep(generation)
        .await
        .unwrap()
        .is_none());
    let bucket = u32::try_from((id - 1) / 10_000).unwrap();
    assert!(search
        .seo_verified_chapters_in_bucket(generation, bucket)
        .await
        .unwrap()
        .iter()
        .any(|candidate| candidate.chapter_id == id));
    pg(
        &url,
        &format!(
            "UPDATE seo_chapter_sweep_checkpoint SET next_step_at=clock_timestamp()
             WHERE render_generation={generation}"
        ),
    );
    let wrapped = search.claim_seo_sweep(generation).await.unwrap().unwrap();
    assert_eq!(wrapped.window().after, 0);
    assert!(wrapped.window().through >= id);
    pg(
        &url,
        &format!(
            "DELETE FROM seo_chapter_sweep_checkpoint WHERE render_generation={generation};
             DELETE FROM seo_chapter_delivery_evidence WHERE render_generation={generation};
             UPDATE chapters SET admin_hold=TRUE WHERE id={id};
             UPDATE outbox_events SET dead_at=clock_timestamp()
             WHERE event_type='GuestPrefixPrepare' AND aggregate_id={id}
               AND delivered_at IS NULL AND dead_at IS NULL"
        ),
    );
}
