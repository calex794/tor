//! PERF-STATIC-13b: advisory same-binary Release experiment.
//! Only the real offline verifier and reader frame decoder are measured.
//! No S3, PostgreSQL, HTTP routes, production data or timing-based CI gate.

use std::{sync::Arc, time::Duration};

use serde_json::{json, Value};
use tokio::time::{sleep_until, Instant};
use tor_storage::services::{
    free_chapter::FreeChapterObject,
    free_pack_proof::verify_full_pack,
    free_pack_read::decode_exact_frame,
    free_pack_write::{prepare_free_pack, PreparedFreePack},
    free_placement::ValidatedPackReference,
};

const CHAPTERS: i64 = 512;
const SAMPLES: u32 = 400;
const PROOFS: u32 = 16;
const READ_PERIOD: Duration = Duration::from_millis(5);
const PROOF_PERIOD: Duration = Duration::from_millis(120);

#[derive(Clone, Copy, Debug)]
enum Mode {
    Idle,
    Inline,
    Offload,
}

fn fixture() -> (Arc<PreparedFreePack>, ValidatedPackReference, u64) {
    // A deterministic highly compressible Unicode corpus near 64 MB decoded.
    // Each chapter respects the canonical character and byte bounds.
    let paragraph = "章节内容和人物对话。\n".repeat(4_000);
    let sources: Vec<_> = (1..=CHAPTERS)
        .map(|id| {
            let body = format!("# Chapter {id}\n{paragraph}");
            let edition = FreeChapterObject::for_markdown(id, id + CHAPTERS, &body).unwrap();
            (edition, body.into_bytes())
        })
        .collect();
    let decoded = sources
        .iter()
        .map(|(edition, _)| edition.size_bytes())
        .sum();
    let pack = prepare_free_pack(
        "tor-private-perf-ci",
        "private/free-packs/ci/perf-static-13b.zst",
        &sources,
    )
    .unwrap();
    let verified = verify_full_pack(
        pack.target(),
        pack.editions(),
        pack.pack_bytes(),
        pack.manifest_bytes(),
    )
    .unwrap();
    assert_eq!(&verified.placement_receipt(), pack.receipt());
    (Arc::new(pack), verified.frames()[0].clone(), decoded)
}

fn micros(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap()
}

fn summary(samples: &[u64]) -> Value {
    if samples.is_empty() {
        return json!({"count": 0, "samples_us": []});
    }
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    let rank = |percent: usize| sorted[(sorted.len() * percent).div_ceil(100) - 1];
    json!({
        "count": samples.len(),
        "p50_us": rank(50),
        "p95_us": rank(95),
        "p99_us": rank(99),
        "max_us": sorted[sorted.len() - 1],
        "samples_us": samples,
    })
}

fn check_proof(pack: &PreparedFreePack) {
    let verified = verify_full_pack(
        pack.target(),
        pack.editions(),
        pack.pack_bytes(),
        pack.manifest_bytes(),
    )
    .unwrap();
    assert_eq!(&verified.placement_receipt(), pack.receipt());
}

async fn timer(epoch: Instant) -> Vec<u64> {
    let mut lag = Vec::new();
    for index in 0..SAMPLES {
        let due = epoch + READ_PERIOD * index;
        sleep_until(due).await;
        lag.push(micros(Instant::now().saturating_duration_since(due)));
        tokio::task::yield_now().await;
    }
    lag
}

#[derive(Default)]
struct ReadSamples {
    start_lag: Vec<u64>,
    completion: Vec<u64>,
    service: Vec<u64>,
}

async fn reader(
    epoch: Instant,
    pack: Arc<PreparedFreePack>,
    frame: ValidatedPackReference,
) -> ReadSamples {
    let offset = usize::try_from(frame.metadata().frame_offset).unwrap();
    let len = usize::try_from(frame.metadata().frame_bytes).unwrap();
    let encoded = &pack.pack_bytes()[offset..offset + len];
    let mut samples = ReadSamples::default();
    for index in 0..SAMPLES {
        let due = epoch + READ_PERIOD * index;
        sleep_until(due).await;
        let started = Instant::now();
        let body = decode_exact_frame(&frame, encoded).unwrap();
        assert_eq!(body.len() as u64, frame.edition().size_bytes());
        let finished = Instant::now();
        samples
            .start_lag
            .push(micros(started.saturating_duration_since(due)));
        samples
            .completion
            .push(micros(finished.saturating_duration_since(due)));
        samples.service.push(micros(finished - started));
        tokio::task::yield_now().await;
    }
    samples
}

async fn proofs(epoch: Instant, pack: Arc<PreparedFreePack>, mode: Mode) -> Vec<u64> {
    let mut durations = Vec::new();
    if matches!(mode, Mode::Idle) {
        return durations;
    }
    for index in 0..PROOFS {
        sleep_until(epoch + PROOF_PERIOD * index).await;
        let started = Instant::now();
        match mode {
            Mode::Inline => check_proof(&pack),
            Mode::Offload => {
                let pack = Arc::clone(&pack);
                tokio::task::spawn_blocking(move || check_proof(&pack))
                    .await
                    .unwrap();
            }
            Mode::Idle => unreachable!(),
        }
        durations.push(micros(started.elapsed()));
        tokio::task::yield_now().await;
    }
    durations
}

async fn trial(pack: Arc<PreparedFreePack>, frame: ValidatedPackReference, mode: Mode) -> Value {
    let epoch = Instant::now() + Duration::from_millis(100);
    let heartbeat = tokio::spawn(timer(epoch));
    let first = tokio::spawn(reader(epoch, Arc::clone(&pack), frame.clone()));
    let second = tokio::spawn(reader(
        epoch + Duration::from_millis(2),
        Arc::clone(&pack),
        frame,
    ));
    let workload = tokio::spawn(proofs(epoch, pack, mode));
    let (lag, one, two, work) = tokio::join!(heartbeat, first, second, workload);
    let lag = lag.unwrap();
    let mut reads = one.unwrap();
    let other = two.unwrap();
    reads.start_lag.extend(other.start_lag);
    reads.completion.extend(other.completion);
    reads.service.extend(other.service);
    let work = work.unwrap();
    assert_eq!(lag.len(), SAMPLES as usize);
    assert_eq!(reads.completion.len(), 2 * SAMPLES as usize);
    assert_eq!(
        work.len(),
        if matches!(mode, Mode::Idle) {
            0
        } else {
            PROOFS as usize
        }
    );
    json!({
        "timer_lag": summary(&lag),
        "reader_start_lag": summary(&reads.start_lag),
        "reader_completion_from_due": summary(&reads.completion),
        "reader_service": summary(&reads.service),
        "proof_wall": summary(&work),
    })
}

// Keep debug all-targets compilation valid while rejecting explicit debug runs.
fn require_release_build() {
    #[cfg(debug_assertions)]
    panic!("use a Release build");
}

#[test]
#[ignore = "advisory Release benchmark; run explicitly in isolated CI"]
fn perf_static_pack_cpu() {
    require_release_build();
    let (pack, frame, decoded) = fixture();
    println!(
        "\nPERF_PACK_FIXTURE {}",
        json!({
            "chapters": CHAPTERS,
            "decoded_bytes": decoded,
            "pack_bytes": pack.pack_bytes().len(),
            "manifest_bytes": pack.manifest_bytes().len(),
            "reader_frame_bytes": frame.edition().size_bytes(),
            "reader_period_ms": READ_PERIOD.as_millis(),
            "proof_period_ms": PROOF_PERIOD.as_millis(),
            "proof_count_per_loaded_case": PROOFS,
        })
    );

    // Warm up the exact verification and decoding paths before any samples.
    check_proof(&pack);
    let meta = frame.metadata();
    let from = meta.frame_offset as usize;
    let to = from + meta.frame_bytes as usize;
    decode_exact_frame(&frame, &pack.pack_bytes()[from..to]).unwrap();

    // Equal trial counts and alternating order; isolated runtime per case.
    for workers in [1, 2] {
        for repeat in 0..4 {
            let order = if repeat % 2 == 0 {
                [Mode::Idle, Mode::Inline, Mode::Offload]
            } else {
                [Mode::Offload, Mode::Inline, Mode::Idle]
            };
            for mode in order {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(workers)
                    .max_blocking_threads(1)
                    .enable_time()
                    .build()
                    .unwrap();
                let result = runtime.block_on(trial(Arc::clone(&pack), frame.clone(), mode));
                println!(
                    "PERF_PACK_CPU {}",
                    json!({
                        "workers": workers,
                        "repeat": repeat,
                        "mode": format!("{mode:?}"),
                        "metrics": result,
                    })
                );
            }
        }
    }
}
