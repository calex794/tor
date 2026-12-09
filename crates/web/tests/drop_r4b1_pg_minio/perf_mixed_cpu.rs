//! PERF-STATIC-13c/d: mixed real CPU primitives + actual loopback S3 Range.
//! Advisory resource evidence, not a production workload or HTTP ACL test.
use super::s3;
use aws_sdk_s3::primitives::ByteStream;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use serde_json::json;
use std::{
    io::Cursor,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{sync::Barrier, time::Instant};
use tor_accounts::services::security::{hash_password, verify_password};
use tor_books::services::chapter_file_import::{fingerprint, parse_text};
use tor_ingest::services::image_pipeline::{process_cover_with_recipe, RECIPE_VERSION};
use tor_storage::{
    repositories::{free_pack_proof_s3::S3PackProofStore, free_pack_range_s3::S3PackFrameStore},
    services::{
        free_chapter::FreeChapterObject,
        free_pack_proof::verify_full_pack,
        free_pack_read::{decode_exact_frame, PackFrameStore},
        free_pack_write::{prepare_free_pack, PreparedFreePack},
        free_placement::ValidatedPackReference,
    },
};

const BUCKET: &str = "tor-perf-mixed-cpu-ci";
const KEY: &str = "private/free-packs/ci/perf-mixed-cpu.zst";
const READS: usize = 100;
const PERIOD: Duration = Duration::from_millis(15);
const PASSWORD: &str = "synthetic-only-benchmark-password";

type Sources = Vec<(FreeChapterObject, Vec<u8>)>;

fn sources() -> Sources {
    let paragraph = "章节内容和人物对话。\n".repeat(4_000);
    (1..=256)
        .map(|id| {
            let body = format!("# Chapter {id}\n{paragraph}");
            let edition = FreeChapterObject::for_markdown(id, id + 256, &body).unwrap();
            (edition, body.into_bytes())
        })
        .collect()
}

fn cover_png() -> Vec<u8> {
    let image = RgbImage::from_fn(1600, 2400, |x, y| {
        Rgb([
            (x % 256) as u8,
            (y % 256) as u8,
            ((x / 3 + y / 7) % 256) as u8,
        ])
    });
    let mut output = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(image)
        .write_to(&mut output, ImageFormat::Png)
        .unwrap();
    output.into_inner()
}

fn rss_kib() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

struct Sampler {
    stop: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<u64>>,
    baseline: u64,
}

impl Sampler {
    fn start() -> Self {
        let baseline = rss_kib();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let worker = std::thread::spawn(move || {
            let mut peak = baseline;
            while !flag.load(Ordering::Acquire) {
                peak = peak.max(rss_kib());
                std::thread::sleep(Duration::from_millis(10));
            }
            peak.max(rss_kib())
        });
        Self {
            stop,
            worker: Some(worker),
            baseline,
        }
    }

    fn finish(mut self) -> (u64, u64, u64) {
        self.stop.store(true, Ordering::Release);
        let peak = self.worker.take().unwrap().join().unwrap();
        (self.baseline, peak, rss_kib())
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Active(Arc<AtomicUsize>);

impl Active {
    fn new(count: Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::AcqRel);
        Self(count)
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Default)]
struct Reads {
    latencies: Vec<u64>,
    overlap: usize,
}

async fn read_frames(
    store: S3PackFrameStore,
    frame: ValidatedPackReference,
    gate: Arc<Barrier>,
    active: Arc<AtomicUsize>,
) -> Reads {
    gate.wait().await;
    let epoch = Instant::now();
    let mut result = Reads::default();
    for index in 0..READS {
        let due = epoch + PERIOD * index as u32;
        tokio::time::sleep_until(due).await;
        let before = active.load(Ordering::Acquire);
        let encoded = store.fetch_frame(&frame).await.unwrap();
        let raw = decode_exact_frame(&frame, &encoded).unwrap();
        assert_eq!(raw.len() as u64, frame.edition().size_bytes());
        result.overlap += usize::from(before > 0);
        result.latencies.push(
            u64::try_from(Instant::now().saturating_duration_since(due).as_micros()).unwrap(),
        );
    }
    result
}

fn start_cpu<F>(gate: Arc<Barrier>, active: Arc<AtomicUsize>, job: F) -> tokio::task::JoinHandle<()>
where
    F: FnOnce() + Send + 'static,
{
    tokio::spawn(async move {
        gate.wait().await;
        let active = Active::new(active);
        tokio::task::spawn_blocking(move || {
            let _active = active;
            job();
        })
        .await
        .unwrap();
    })
}

struct Fixture {
    client: aws_sdk_s3::Client,
    prepared: Arc<PreparedFreePack>,
    frame: ValidatedPackReference,
    sources: Arc<Sources>,
    image: Arc<Vec<u8>>,
    import: Arc<String>,
    hash: Arc<String>,
}

async fn phase(fixture: &Fixture, mixed: bool) {
    // All assets are prepared before both phases; RSS includes the same retained
    // fixtures, and the reported delta is sampled process memory, not allocator
    // live bytes or whole-host RSS.
    let sampler = Sampler::start();
    let active = Arc::new(AtomicUsize::new(0));
    // Two Range readers, two password lanes, one each compression, cover,
    // parser and full S3 proof in the loaded phase.
    let gate = Arc::new(Barrier::new(if mixed { 8 } else { 2 }));
    let store = S3PackFrameStore::new(fixture.client.clone());
    let first = tokio::spawn(read_frames(
        store.clone(),
        fixture.frame.clone(),
        gate.clone(),
        active.clone(),
    ));
    let second = tokio::spawn(read_frames(
        store,
        fixture.frame.clone(),
        gate.clone(),
        active.clone(),
    ));
    let mut jobs = Vec::new();
    if mixed {
        for _ in 0..2 {
            let hash = fixture.hash.clone();
            jobs.push(start_cpu(gate.clone(), active.clone(), move || {
                for _ in 0..3 {
                    assert!(verify_password(PASSWORD, &hash));
                }
            }));
        }
        let sources = fixture.sources.clone();
        let prepared = fixture.prepared.clone();
        jobs.push(start_cpu(gate.clone(), active.clone(), move || {
            let compressed = prepare_free_pack(BUCKET, KEY, &sources).unwrap();
            assert_eq!(compressed.receipt(), prepared.receipt());
        }));
        let image = fixture.image.clone();
        jobs.push(start_cpu(gate.clone(), active.clone(), move || {
            for _ in 0..2 {
                let variants =
                    process_cover_with_recipe(&image, "image/png", RECIPE_VERSION).unwrap();
                assert_eq!(variants.len(), 2);
                assert!(variants.iter().all(|variant| !variant.bytes.is_empty()));
            }
        }));
        let import = fixture.import.clone();
        jobs.push(start_cpu(gate.clone(), active.clone(), move || {
            for _ in 0..12 {
                let chapters = parse_text("mixed.txt", &import).unwrap();
                assert_eq!(chapters.len(), 400);
                assert_ne!(fingerprint(1, &chapters), [0; 32]);
            }
        }));
        let prepared = fixture.prepared.clone();
        let proof = S3PackProofStore::new(fixture.client.clone());
        let proof_gate = gate.clone();
        let proof_active = active.clone();
        jobs.push(tokio::spawn(async move {
            proof_gate.wait().await;
            let _active = Active::new(proof_active);
            for _ in 0..4 {
                let verified = proof
                    .verify_independent_full_get(prepared.target(), prepared.editions())
                    .await
                    .unwrap();
                assert_eq!(&verified.placement_receipt(), prepared.receipt());
            }
        }));
    }
    let started = Instant::now();
    let (mut one, two) = tokio::time::timeout(Duration::from_secs(90), async {
        let (one, two) = tokio::join!(first, second);
        for job in jobs {
            job.await.unwrap();
        }
        (one.unwrap(), two.unwrap())
    })
    .await
    .expect("bounded mixed fixture completed");
    one.latencies.extend(two.latencies);
    one.overlap += two.overlap;
    assert_eq!(one.latencies.len(), 2 * READS);
    if mixed {
        assert!(one.overlap > 0, "no read observed concurrent work");
    } else {
        assert_eq!(one.overlap, 0);
    }
    one.latencies.sort_unstable();
    let n = one.latencies.len();
    let (baseline, peak, after) = sampler.finish();
    println!(
        "PERF_STATIC_MIXED_CPU {}",
        json!({
            "mode": if mixed { "mixed" } else { "idle" },
            "release": !cfg!(debug_assertions),
            "samples": n,
            "overlap": one.overlap,
            "p50_us": one.latencies[(n * 50).div_ceil(100) - 1],
            "p95_us": one.latencies[(n * 95).div_ceil(100) - 1],
            "p99_us": one.latencies[(n * 99).div_ceil(100) - 1],
            "max_us": one.latencies[n - 1],
            "rss_baseline_kib": baseline,
            "rss_peak_sampled_kib": peak,
            "rss_after_kib": after,
            "elapsed_ms": started.elapsed().as_millis(),
        })
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires isolated loopback MinIO in paid-private-e2e"]
async fn perf_static_mixed_cpu_lanes_and_s3_range_rss() {
    let client = s3();
    client.create_bucket().bucket(BUCKET).send().await.unwrap();
    let sources = Arc::new(sources());
    let prepared = Arc::new(prepare_free_pack(BUCKET, KEY, &sources).unwrap());
    for (key, bytes) in [
        (&prepared.target().pack_key, prepared.pack_bytes()),
        (&prepared.target().manifest_key, prepared.manifest_bytes()),
    ] {
        client
            .put_object()
            .bucket(BUCKET)
            .key(key)
            .if_none_match("*")
            .body(ByteStream::from(bytes.to_vec()))
            .send()
            .await
            .unwrap();
    }
    let verified = verify_full_pack(
        prepared.target(),
        prepared.editions(),
        prepared.pack_bytes(),
        prepared.manifest_bytes(),
    )
    .unwrap();
    use std::fmt::Write as _;
    let body = "x".repeat(1300);
    let mut import = String::with_capacity(540_000);
    for n in 1..=400 {
        writeln!(import, "Глава {n}: Benchmark\n{body}").expect("writing to String");
    }
    let fixture = Fixture {
        client,
        prepared,
        frame: verified.frames()[0].clone(),
        sources,
        image: Arc::new(cover_png()),
        import: Arc::new(import),
        hash: Arc::new(hash_password(PASSWORD).unwrap()),
    };
    phase(&fixture, false).await;
    phase(&fixture, true).await;
    // The test owns this unique disposable bucket; remove only its two keys.
    for key in [
        &fixture.prepared.target().pack_key,
        &fixture.prepared.target().manifest_key,
    ] {
        fixture
            .client
            .delete_object()
            .bucket(BUCKET)
            .key(key)
            .send()
            .await
            .unwrap();
    }
    fixture
        .client
        .delete_bucket()
        .bucket(BUCKET)
        .send()
        .await
        .unwrap();
}
