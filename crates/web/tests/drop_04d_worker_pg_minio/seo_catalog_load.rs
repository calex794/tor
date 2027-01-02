//! AUTH-READ: reuse the real 25k/100k PACK import catalog.
//! Synthetic matching receipts are used ONLY for metadata-query stress in
//! this disposable DB. The separately measured refreshes use real S3 reads,
//! exact source verification and the canonical renderer.
use super::{pg, Fixture};
use std::time::{Duration, Instant};
use tor_reading::repositories::PgReader;
use tor_search::{
    domain::{seo::SeoMode, seo_urls::TrustedSeoOrigin},
    repositories::seo_chapter_evidence::SeoEvidenceWindow,
    PgSearch,
};
use tor_web::seo_http::{
    chapter_checkpoint::{advance_with_store, SweepOutcome},
    chapter_refresh::{refresh_with_store, RefreshOutcome},
    chapter_sitemap::ChapterSitemap,
};

const DENSE: i64 = i64::MAX - 10;
const REAL: i64 = i64::MAX - 11;
const ORIGIN: &str = "https://pandaolate.ru";

fn chapter_urls(xml: &str) -> Vec<u64> {
    xml.split("<loc>")
        .skip(1)
        .map(|loc| {
            loc.strip_prefix("https://pandaolate.ru/reader/")
                .unwrap()
                .split_once("</loc>")
                .unwrap()
                .0
                .parse()
                .unwrap()
        })
        .collect()
}

fn p95_us(mut values: Vec<u128>) -> u128 {
    values.sort_unstable();
    values[(values.len() * 95).div_ceil(100) - 1]
}

fn bucket(id: u64) -> u32 {
    u32::try_from((id - 1) / 10_000).unwrap()
}

fn seed_dense_metadata(f: &Fixture) {
    // Fixture-only copy of the exact reviewed F fingerprint. Deliberately
    // bypasses the real renderer bridge ONLY to stress the dense XML query.
    // A changed fingerprint makes the cardinality assertions fail.
    pg(
        &f.url,
        &format!(
            "INSERT INTO seo_chapter_delivery_evidence
                 (render_generation,chapter_id,book_id,version_id,policy_revision,
                  fact_sha256,body_sha256,body_bytes)
             SELECT {DENSE},c.id,b.id,v.id,b.guest_policy_revision,
                  sha256(convert_to(jsonb_build_array(
    b.id,c.id,v.id,c.chapter_no,b.guest_policy_revision,
    b.guest_read_mode,b.guest_open_through_chapter_no,b.guest_preview_percent,
    b.seo_index_owner,b.shadow_enabled,
    v.body_markdown IS NOT NULL,encode(v.content_sha256,'hex'),
    a.generation,g.placement_kind,g.pack_id,encode(g.content_sha256,'hex'),
    g.size_bytes,g.frame_offset,g.frame_bytes,
    pack.bucket,pack.object_key,encode(pack.pack_sha256,'hex'),
    encode(pack.manifest_sha256,'hex'),
    s3.bucket,encode(s3.sha256,'hex'),s3.size_bytes,
    admission.chapter_id IS NOT NULL,admission.sealed_at IS NOT NULL
)::text,'UTF8')),
                  v.content_sha256,g.size_bytes::integer
             FROM chapters c
             JOIN books b ON b.id=c.book_id
             JOIN chapter_publications p ON p.chapter_id=c.id
             JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
             
    LEFT JOIN free_edition_active_storage a
      ON a.chapter_id=c.id AND a.version_id=v.id
    LEFT JOIN free_edition_storage_generations g
      ON g.chapter_id=a.chapter_id AND g.version_id=a.version_id
     AND g.generation=a.generation
    LEFT JOIN free_storage_packs pack ON pack.id=g.pack_id
    LEFT JOIN free_chapter_storage_objects s3
      ON s3.chapter_id=c.id AND s3.version_id=v.id
    LEFT JOIN d001_free_single_admission_gates admission
      ON admission.chapter_id=c.id AND admission.version_id=v.id
             WHERE c.book_id={}",
            f.book
        ),
    );
}

pub(super) async fn check(f: &Fixture, total: usize) {
    assert!(f.url.contains("@127.0.0.1:5432/") && f.url.ends_with("/tor_test"));
    pg(
        &f.url,
        &format!(
            "UPDATE books SET visibility='public',access_level='basic',
                 seo_index_owner='pandaolate' WHERE id={};
             DELETE FROM seo_chapter_delivery_evidence WHERE render_generation IN ({DENSE},{REAL});
             DELETE FROM seo_chapter_sweep_checkpoint WHERE render_generation={REAL}",
            f.book
        ),
    );
    let ids: Vec<u64> = pg(
        &f.url,
        &format!(
            "SELECT id FROM chapters WHERE book_id={} ORDER BY id",
            f.book
        ),
    )
    .lines()
    .map(|id| id.parse().unwrap())
    .collect();
    assert_eq!(ids.len(), total);
    let first = ids[0];
    let last = *ids.last().unwrap();
    let pool = f.catalog.pool();
    let search = PgSearch::new(pool.clone());
    let reader = PgReader::new(pool);
    let author = f.author();
    let origin = TrustedSeoOrigin::from_config(ORIGIN).unwrap();
    let dense = ChapterSitemap::new(SeoMode::Public, true, true, origin.clone(), DENSE).unwrap();
    let real = ChapterSitemap::new(SeoMode::Public, true, true, origin.clone(), REAL).unwrap();

    seed_dense_metadata(f);
    let started = Instant::now();
    let index = dense
        .prepare_index(&search, 1)
        .await
        .expect("dense SEO index deadline");
    let index_ms = started.elapsed().as_millis();
    assert!(index.contains(&format!("/sitemaps/chapters/{}</loc>", bucket(last))));
    let mut shard_ms = Vec::new();
    let mut seen = Vec::new();
    for part in bucket(first)..=bucket(last) {
        let started = Instant::now();
        let xml = dense.prepare_shard(&search, part).await.unwrap();
        shard_ms.push(started.elapsed().as_millis());
        let found = chapter_urls(&xml);
        assert!(found.len() <= 10_000);
        seen.extend(found);
    }
    assert_eq!(seen, ids);
    shard_ms.sort_unstable();
    let shard_p95_ms = shard_ms[(shard_ms.len() * 95).div_ceil(100) - 1];

    // Start the real cursor at the first fixture chapter. Do not refresh
    // unrelated books created by earlier tests in this CI process.
    pg(
        &f.url,
        &format!(
            "INSERT INTO seo_chapter_sweep_checkpoint
                 (render_generation,after_chapter_id,through_chapter_id,lease_epoch)
             VALUES ({REAL},{},{last},1)",
            first - 1
        ),
    );
    // Shared PgPool, one actual leased PACK delivery, ordinary TOC and
    // concurrent dense sitemap lookups. Each sitemap still owns its 4s
    // deadline; the worker owns its existing 20s/30s delivery budgets.
    let mixed = Instant::now();
    let (step, index, shard, toc) = tokio::time::timeout(Duration::from_secs(45), async {
        tokio::join!(
            advance_with_store(&search, &reader, SeoMode::Public, &origin, REAL, &author),
            dense.prepare_index(&search, 1),
            dense.prepare_shard(&search, bucket(last)),
            reader.public_book_page(f.book as u64, 100, None),
        )
    })
    .await
    .expect("mixed workload deadline");
    let SweepOutcome::Advanced(step) = step.unwrap() else {
        panic!("initial leased refresh must settle");
    };
    assert_eq!(step.scan.chapter_id, Some(first));
    assert_eq!(step.outcome, RefreshOutcome::Stored);
    assert!(index
        .unwrap()
        .contains(&format!("/sitemaps/chapters/{}</loc>", bucket(last))));
    assert!(chapter_urls(&shard.unwrap()).contains(&last));
    assert_eq!(toc.unwrap().unwrap().chapters.len(), total.min(100));
    let mixed_ms = mixed.elapsed().as_millis();

    // Sample actual remote delivery from across the imported catalog;
    // do not claim that every synthetic dense receipt was rendered.
    let mut samples = vec![first];
    let mut delivery_ms = Vec::new();
    for index in 1..=7 {
        let id = ids[(total - 1) * index / 7];
        if samples.contains(&id) {
            continue;
        }
        let started = Instant::now();
        let step = refresh_with_store(
            &search,
            &reader,
            SeoMode::Public,
            &origin,
            SeoEvidenceWindow {
                render_generation: REAL,
                after: id - 1,
                through: id,
            },
            &author,
        )
        .await
        .unwrap();
        assert_eq!(step.scan.chapter_id, Some(id));
        assert_eq!(step.outcome, RefreshOutcome::Stored);
        delivery_ms.push(started.elapsed().as_millis());
        samples.push(id);
    }
    let mut real_urls = Vec::new();
    for part in bucket(first)..=bucket(last) {
        real_urls.extend(chapter_urls(
            &real.prepare_shard(&search, part).await.unwrap(),
        ));
    }
    assert_eq!(real_urls, samples);
    let inspection = search.seo_inspection_sample(REAL, 42).await.unwrap();
    assert!(!inspection.is_empty() && inspection.len() <= 12);
    for chapter in inspection {
        assert!(real_urls.contains(&chapter.id()));
        assert!(search.seo_inspection_current(REAL, chapter).await.unwrap());
    }
    let inspected = tor_search::domain::seo_urls::ChapterUrl::from_id(last).unwrap();
    assert!(search
        .seo_inspection_current(REAL, inspected)
        .await
        .unwrap());
    assert!(!search
        .seo_inspection_current(REAL - 2, inspected)
        .await
        .unwrap());

    let mut extended_deliveries = 0;
    if total > 100_000 {
        // Explicit isolated tiers only. Measure each TOC operation both
        // alone and alongside a real source verification. These immediate
        // calls do not model managed-worker cadence or provider throughput.
        let mut baseline_toc = Vec::with_capacity(256);
        for _ in 0..256 {
            let started = Instant::now();
            let page = reader.public_book_page(f.book as u64, 100, None).await;
            baseline_toc.push(started.elapsed().as_micros());
            assert_eq!(page.unwrap().unwrap().chapters.len(), 100);
        }
        let mut mixed_toc = Vec::with_capacity(256);
        let mut refresh_times = Vec::with_capacity(256);
        let started = Instant::now();
        for &id in &ids[1..=256] {
            let ((step, refresh_us), (page, toc_us)) = tokio::join!(
                async {
                    let started = Instant::now();
                    let step = refresh_with_store(
                        &search,
                        &reader,
                        SeoMode::Public,
                        &origin,
                        SeoEvidenceWindow {
                            render_generation: REAL,
                            after: id - 1,
                            through: id,
                        },
                        &author,
                    )
                    .await;
                    (step, started.elapsed().as_micros())
                },
                async {
                    let started = Instant::now();
                    let page = reader.public_book_page(f.book as u64, 100, None).await;
                    (page, started.elapsed().as_micros())
                },
            );
            refresh_times.push(refresh_us);
            mixed_toc.push(toc_us);
            let step = step.unwrap();
            assert_eq!(step.scan.chapter_id, Some(id));
            assert_eq!(step.outcome, RefreshOutcome::Stored);
            assert_eq!(page.unwrap().unwrap().chapters.len(), 100);
        }
        extended_deliveries = 256;
        let rate = 256.0 / started.elapsed().as_secs_f64();
        let needed = total as f64 / (3.0 * 86400.0);
        println!("SEO_MIXED_SAMPLE rows={total} verified=256 rate={rate:.4} needed={needed:.4}");
        println!(
            "SEO_MIXED_LATENCY toc_baseline_p95_us={} toc_mixed_p95_us={} refresh_p95_us={}",
            p95_us(baseline_toc),
            p95_us(mixed_toc),
            p95_us(refresh_times)
        );
        super::seo_worker_sample::check(f, &ids, REAL, &origin).await;
    }

    // Reject a short stale tail without overlooking a lower exact receipt.
    if total > 3 {
        pg(
            &f.url,
            &format!(
                "UPDATE seo_chapter_delivery_evidence
                 SET fact_sha256=decode(repeat('a5',32),'hex')
                 WHERE render_generation={DENSE} AND chapter_id IN (
                   SELECT chapter_id FROM seo_chapter_delivery_evidence
                   WHERE render_generation={DENSE}
                   ORDER BY chapter_id DESC LIMIT 3
                 )"
            ),
        );
        let max = tokio::time::timeout(
            Duration::from_secs(4),
            search.seo_max_verified_chapter_id(DENSE),
        )
        .await
        .expect("short stale tail deadline")
        .unwrap();
        assert_eq!(max, ids[total - 4]);
    }

    // All dense receipts now mismatch the current fingerprint but retain
    // a matching policy revision and fresh timestamps. This intentionally
    // exercises the index's worst-case stale high-water discovery.
    pg(
        &f.url,
        &format!(
            "UPDATE seo_chapter_delivery_evidence
             SET fact_sha256=decode(repeat('a5',32),'hex')
             WHERE render_generation={DENSE}"
        ),
    );
    println!(
        "AUTH_READ_SEO_DENSE_PROBE index_ms={index_ms} shard_p95_ms={shard_p95_ms} mixed_ms={mixed_ms}"
    );
    let stale = Instant::now();
    let index = dense
        .prepare_index(&search, 1)
        .await
        .expect("all-stale SEO index deadline");
    let stale_index_ms = stale.elapsed().as_millis();
    println!("AUTH_READ_SEO_STALE_PROBE index_ms={stale_index_ms}");
    assert!(!index.contains("/sitemaps/chapters/"));
    assert!(chapter_urls(&dense.prepare_shard(&search, bucket(last)).await.unwrap()).is_empty());

    // A sparse index must skip the stale tail and find the one real receipt.
    let step = refresh_with_store(
        &search,
        &reader,
        SeoMode::Public,
        &origin,
        SeoEvidenceWindow {
            render_generation: DENSE,
            after: first - 1,
            through: first,
        },
        &author,
    )
    .await
    .unwrap();
    assert_eq!(step.outcome, RefreshOutcome::Stored);
    let sparse = Instant::now();
    let index = dense
        .prepare_index(&search, 1)
        .await
        .expect("sparse SEO index deadline");
    let sparse_index_ms = sparse.elapsed().as_millis();
    assert!(index.contains(&format!("/sitemaps/chapters/{}</loc>", bucket(first))));
    assert!(!index.contains(&format!("/sitemaps/chapters/{}</loc>", bucket(first) + 1)));
    assert_eq!(
        chapter_urls(&dense.prepare_shard(&search, bucket(first)).await.unwrap()),
        vec![first]
    );

    // A live revocation removes even genuinely rendered evidence.
    pg(
        &f.url,
        &format!("UPDATE books SET admin_hold=TRUE WHERE id={}", f.book),
    );
    assert!(!search
        .seo_inspection_current(REAL, inspected)
        .await
        .unwrap());
    assert!(!real
        .prepare_index(&search, 1)
        .await
        .unwrap()
        .contains("/sitemaps/chapters/"));
    pg(
        &f.url,
        &format!(
            "DELETE FROM seo_chapter_delivery_evidence WHERE render_generation IN ({DENSE},{REAL});
             DELETE FROM seo_chapter_sweep_checkpoint WHERE render_generation={REAL}"
        ),
    );
    println!(
        "AUTH_READ_SEO_LOAD_PASS catalog={total} synthetic_dense={total} real_deliveries={} index_ms={index_ms} shard_p95_ms={shard_p95_ms} mixed_ms={mixed_ms} stale_index_ms={stale_index_ms} sparse_index_ms={sparse_index_ms} sampled_delivery_max_ms={}",
        samples.len() + 1 + extended_deliveries,
        delivery_ms.into_iter().max().unwrap_or(0)
    );
}
