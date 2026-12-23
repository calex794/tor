//! S060. Cold sweep of a whole book in disposable PG18 and loopback MinIO.
//! The regular worker owns its lease, checkpoints, pacing and source reads.
//! Guest requests use the same pool and store but cannot populate the sitemap.
use super::*;
use std::{
    collections::BTreeSet,
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};
use tor_contracts::paid_delivery::{EncryptedObjectRef, VerifiedChapterSourcePort};
use tor_reading::repositories::PgReader;
use tor_search::{
    domain::{seo::SeoMode, seo_urls::TrustedSeoOrigin},
    PgSearch,
};
use tor_web::seo_http::{chapter_runtime, chapter_sitemap::ChapterSitemap};

#[path = "seo_concurrent_readers.rs"]
mod concurrent;
#[path = "seo_reader_admission.rs"]
mod reader_admission;

const GENERATION: i64 = 810000003;
const LOAD_GENERATION: i64 = 810000004;

struct MeasuredSource {
    source: Arc<dyn VerifiedChapterSourcePort>,
    started: AtomicU64,
    reads: AtomicU64,
    bytes: AtomicU64,
}

#[async_trait::async_trait]
impl VerifiedChapterSourcePort for MeasuredSource {
    async fn read_verified_chapter(
        &self,
        pinned: ChapterVersionRef,
        encrypted: &EncryptedObjectRef,
        sha256: &[u8; 32],
    ) -> Result<String, DeliveryError> {
        self.started.fetch_add(1, Ordering::SeqCst);
        let body = self
            .source
            .read_verified_chapter(pinned, encrypted, sha256)
            .await?;
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.bytes
            .fetch_add(encrypted.object.size_bytes, Ordering::Relaxed);
        Ok(body)
    }
}

fn chapter_text(number: usize) -> String {
    let mut body = format!("Глава {number}");
    for paragraph in 1..=128 {
        let value = (number * 7919 + paragraph * 104729) % 1_000_003;
        body.push_str(&format!(
            "\n\nАбзац {paragraph}. За поворотом дороги стоял дом с номером {value}."
        ));
    }
    body
}

async fn publish(
    url: &str,
    owner: i64,
    publisher: &PgPaidAuthorPublisher<S3PrivateStore>,
    count: usize,
) -> (i64, Vec<i64>) {
    let book = scalar(
        url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,
                               access_level,seo_index_owner)
             VALUES('ci:seo-rebuild','ru','S060','public',{owner},'basic','pandaolate')
             RETURNING id"
        ),
    );
    for number in 1..=count + 1 {
        let entry = save_chapter(SaveChapterRequest {
            book_id: book as u64,
            chapter_id: None,
            number: i32::try_from(number).unwrap(),
            expected_revision: 0,
            title: &format!("Глава {number}"),
            body: &chapter_text(number),
            access: "paid",
            price_amount: 175,
            command_key: &generate_session_token(),
        })
        .unwrap();
        publisher.publish_bodyless(owner, &entry).await.unwrap();
    }
    // Only the disposable tariff changes. Keep the final edition PAID.
    let rows = pg(
        url,
        &format!(
            "UPDATE chapters SET access_level='free',price_amount=0,edit_revision=edit_revision+1
             WHERE book_id={book} AND chapter_no<={count};
             SELECT c.id FROM chapters c
             JOIN chapter_publications p ON p.chapter_id=c.id
             JOIN chapter_versions v ON v.id=p.version_id
             WHERE c.book_id={book} AND v.body_markdown IS NULL AND v.storage_object_id IS NOT NULL
             ORDER BY c.chapter_no"
        ),
    );
    let ids: Vec<i64> = rows.lines().map(|line| line.parse().unwrap()).collect();
    assert_eq!(ids.len(), count + 1);
    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
    (book, ids)
}

async fn attempt(app: &Router, ids: &[i64], index: usize) -> Option<u128> {
    let pos = index % ids.len();
    let path = format!("/api/v1/chapters/{}/free-grant?format=source", ids[pos]);
    let start = Instant::now();
    let response = private_get(app, &path, None).await;
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    if response.status() == StatusCode::TOO_MANY_REQUESTS {
        assert!(html_body(response).await.is_empty());
        return None;
    }
    assert_eq!(response.status(), StatusCode::OK);
    let actual = html_body(response).await;
    let micros = start.elapsed().as_micros();
    assert_eq!(actual, chapter_text(pos + 1));
    Some(micros)
}

async fn read(app: &Router, ids: &[i64], index: usize) -> u128 {
    attempt(app, ids, index).await.expect("throttled")
}

fn p95(samples: &mut [u128]) -> u128 {
    samples.sort_unstable();
    samples[(samples.len() * 95).div_ceil(100) - 1]
}

async fn links(search: &PgSearch, map: &ChapterSitemap, ids: &[i64]) -> Vec<String> {
    let buckets: BTreeSet<_> = ids.iter().map(|id| ((id - 1) / 10_000) as u32).collect();
    let mut result = Vec::new();
    for bucket in buckets {
        let xml = map.prepare_shard(search, bucket).await.unwrap();
        for entry in xml.split("<loc>").skip(1) {
            result.push(entry.split_once("</loc>").unwrap().0.to_owned());
        }
    }
    result
}

pub(super) async fn verify(
    url: &str,
    owner: i64,
    app: &Router,
    accounts: &PgAccounts,
    publisher: &PgPaidAuthorPublisher<S3PrivateStore>,
    legacy: &S3FreeChapterStore,
    source: Arc<dyn VerifiedChapterSourcePort>,
) {
    let extended = env::var("TOR_CI_DROP_U_READER_LOAD").as_deref() == Ok("1")
        || env::var("GITHUB_HEAD_REF").is_ok_and(|name| name.starts_with("f/seo-"));
    let count = if extended { 1000 } else { 8 };
    let (book, ids) = publish(url, owner, publisher, count).await;
    let free = &ids[..count];
    let first = ids[0] - 1;
    let last = ids[count];
    let pool = accounts.pool().clone();
    let search = PgSearch::new(pool.clone());
    let origin = TrustedSeoOrigin::from_config("https://pandaolate.ru").unwrap();
    let generation = GENERATION;
    let sitemap =
        ChapterSitemap::new(SeoMode::Public, true, true, origin.clone(), generation).unwrap();
    let author = PgFreeAuthorPublisher::new(
        PgFreeS3Publication::new(pool.clone()),
        legacy.clone(),
        STORE.to_owned(),
    )
    .unwrap();
    let launch = |generation: i64| {
        let measured = Arc::new(MeasuredSource {
            source: source.clone(),
            started: AtomicU64::new(0),
            reads: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
        });
        // Isolate this book from earlier tests. Start past all publication hints
        // so the measured cold pass cannot benefit from the priority queue.
        pg(
            url,
            &format!(
                "INSERT INTO seo_chapter_sweep_checkpoint
                 (render_generation,after_chapter_id,through_chapter_id,lease_epoch,
                  publication_at,publication_id)
                 VALUES({generation},{first},{last},1,clock_timestamp(),
                        '00000000-0000-0000-0000-000000000000')"
            ),
        );
        let started = Instant::now();
        let worker = chapter_runtime::start_with_encrypted(
            PgSearch::new(pool.clone()),
            PgReader::new(pool.clone()),
            author.clone(),
            origin.clone(),
            generation,
            (PgFreeS3Ref::new(pool.clone()), measured.clone()),
        );
        let done = format!(
            "SELECT count(*) FROM seo_chapter_sweep_checkpoint
             WHERE render_generation={generation} AND after_chapter_id={last}
               AND through_chapter_id={last} AND lease_until IS NULL"
        );
        (started, worker, measured, done)
    };
    let mut baseline = Vec::new();
    let pause = Duration::from_millis(50);
    let samples = if extended { 240 } else { 16 };
    for index in 0..samples {
        baseline.push(read(app, free, index).await);
        tokio::time::sleep(pause).await;
    }
    assert!(links(&search, &sitemap, &ids).await.is_empty());
    let (started, worker, measured, done) = launch(GENERATION);
    let mut mixed = Vec::new();
    let mut overlap = Vec::new();
    loop {
        assert!(!worker.is_finished());
        assert!(started.elapsed() < Duration::from_secs(600));
        let completed = measured.reads.load(Ordering::SeqCst);
        let latency = read(app, free, mixed.len()).await;
        mixed.push(latency);
        if measured.started.load(Ordering::SeqCst) > completed {
            overlap.push(latency);
        }
        if mixed.len().is_multiple_of(8) && scalar(url, &done) == 1 {
            break;
        }
        tokio::time::sleep(pause).await;
    }
    let elapsed_ms = started.elapsed().as_millis();
    worker.abort();
    assert!(worker.await.unwrap_err().is_cancelled());
    let reads = measured.reads.load(Ordering::Relaxed);
    let bytes = measured.bytes.load(Ordering::Relaxed);
    assert_eq!(measured.started.load(Ordering::SeqCst), reads);
    assert_eq!(reads, count as u64);
    assert!(bytes > 0);
    let expected: Vec<_> = free
        .iter()
        .map(|id| format!("https://pandaolate.ru/reader/{id}"))
        .collect();
    assert_eq!(links(&search, &sitemap, &ids).await, expected);
    if !overlap.is_empty() {
        let n = overlap.len();
        let us = p95(&mut overlap);
        println!("S060_SOURCE_OVERLAP requests={n} p95_us={us}");
    }
    let base_us = p95(&mut baseline);
    let mixed_us = p95(&mut mixed);
    println!(
        "S060_REBUILD free={count} paid=1 reads={reads} ciphertext_bytes={bytes} elapsed_ms={elapsed_ms} baseline_requests={} baseline_p95_us={base_us} mixed_requests={} mixed_p95_us={mixed_us}",
        baseline.len(),
        mixed.len()
    );

    let mut second = None;
    if extended {
        let generation = LOAD_GENERATION;
        let map =
            ChapterSitemap::new(SeoMode::Public, true, true, origin.clone(), generation).unwrap();
        concurrent::phase(app, free, "baseline", None).await;
        assert!(links(&search, &map, &ids).await.is_empty());
        let (start, handle, meter, done) = launch(generation);
        concurrent::phase(app, free, "mixed", Some(&meter)).await;
        let during_ms = start.elapsed().as_millis();
        let during = meter.reads.load(Ordering::SeqCst);
        let cursor = scalar(
            url,
            &format!(
                "SELECT after_chapter_id FROM seo_chapter_sweep_checkpoint
                 WHERE render_generation={generation}"
            ),
        );
        assert!(first < cursor && cursor < last);
        while scalar(url, &done) != 1 {
            assert!(!handle.is_finished());
            assert!(start.elapsed() < Duration::from_secs(600));
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        let total_ms = start.elapsed().as_millis();
        handle.abort();
        assert!(handle.await.unwrap_err().is_cancelled());
        assert_eq!(meter.started.load(Ordering::SeqCst), reads);
        assert_eq!(meter.reads.load(Ordering::SeqCst), reads);
        assert_eq!(links(&search, &map, &ids).await, expected);
        assert_eq!(links(&search, &sitemap, &ids).await, expected);
        println!(
            "S060_CONCURRENT_REBUILD during_ms={during_ms} during_reads={during} total_ms={total_ms} total_reads={reads}"
        );
        second = Some(map);
    }
    reader_admission::verify_and_hide(url, accounts, app, book, free[0]).await;
    assert!(links(&search, &sitemap, &ids).await.is_empty());
    if let Some(map) = second {
        assert!(links(&search, &map, &ids).await.is_empty());
        println!("S060_CONCURRENT_READERS_OK");
    }
    println!("S060_ENCRYPTED_REBUILD_OK");
}
