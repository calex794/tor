//! S060. Repeat the same guest schedule with the production worker off and on.
//! Count admission refusals separately from delivery latency. Never retry them.
use super::*;
use std::sync::atomic::AtomicUsize;
use tokio::{sync::Barrier, task::JoinSet, time::sleep_until};

const CLIENTS: usize = 32;
const INTERVAL: Duration = Duration::from_millis(8);

#[derive(Default)]
struct Activity {
    current: AtomicUsize,
    peak: AtomicUsize,
}

async fn sample(app: &Router, ids: &[i64], index: usize, activity: &Activity) -> Option<u128> {
    let count = activity.current.fetch_add(1, Ordering::SeqCst) + 1;
    activity.peak.fetch_max(count, Ordering::SeqCst);
    let response = tokio::time::timeout(Duration::from_secs(10), attempt(app, ids, index))
        .await
        .expect("guest source request timed out");
    activity.current.fetch_sub(1, Ordering::SeqCst);
    response
}

async fn run(
    app: &Router,
    ids: Arc<[i64]>,
    phase: &str,
    worker: Option<&MeasuredSource>,
    burst: bool,
) {
    let rounds = if burst { 16 } else { 80 };
    let schedule = if burst { "burst" } else { "paced" };
    let barrier = Arc::new(Barrier::new(CLIENTS));
    let activity = Arc::new(Activity::default());
    let mut tasks = JoinSet::new();
    let progress = || worker.map_or(0, |source| source.reads.load(Ordering::SeqCst));
    let before = progress();
    let start = tokio::time::Instant::now();
    for client in 0..CLIENTS {
        let app = app.clone();
        let ids = ids.clone();
        let barrier = barrier.clone();
        let activity = activity.clone();
        tasks.spawn(async move {
            let mut samples = Vec::with_capacity(rounds);
            for round in 0..rounds {
                let index = round * CLIENTS + client;
                let slot = if burst { round * CLIENTS } else { index };
                sleep_until(start + INTERVAL * u32::try_from(slot).unwrap()).await;
                if burst {
                    barrier.wait().await;
                }
                samples.push(sample(&app, &ids, index, &activity).await);
            }
            samples
        });
    }
    let mut delivered = Vec::new();
    let mut rejected = vec![0; rounds];
    while let Some(task) = tasks.join_next().await {
        for (round, result) in task.unwrap().into_iter().enumerate() {
            match result {
                Some(us) => delivered.push(us),
                None => rejected[round] += 1,
            }
        }
    }
    let elapsed_ms = start.elapsed().as_millis();
    let reads = progress() - before;
    let peak = activity.peak.load(Ordering::SeqCst);
    let ok = delivered.len();
    let limited: usize = rejected.iter().sum();
    assert_eq!(ok + limited, rounds * CLIENTS);
    assert_eq!(activity.current.load(Ordering::SeqCst), 0);
    assert!(ok > 0);
    delivered.sort_unstable();
    let percentile = |p: usize| delivered[(ok * p).div_ceil(100) - 1];
    println!(
        "S060_READERS phase={phase} schedule={schedule} clients={CLIENTS} peak={peak} ok={ok} http_429={limited} elapsed_ms={elapsed_ms} seo_reads={reads} p50_us={} p95_us={} p99_us={}",
        percentile(50),
        percentile(95),
        percentile(99)
    );
    if burst {
        // The real admission gate allows 16 simultaneous source requests.
        assert!(peak >= 16);
        assert!(rejected.iter().all(|count| *count <= CLIENTS - 16));
    } else {
        assert_eq!(limited, 0, "paced requests hit the admission limit");
        if worker.is_some() {
            assert!(reads > 0, "no SEO progress during sustained traffic");
        }
    }
}

pub(super) async fn phase(
    app: &Router,
    free: &[i64],
    phase: &str,
    worker: Option<&MeasuredSource>,
) {
    let ids = Arc::<[i64]>::from(free);
    run(app, ids.clone(), phase, worker, false).await;
    run(app, ids, phase, worker, true).await;
}
