//! Opt-in real HTTP/S3 reader load while the managed tariff queue drains.
use super::*;
use std::time::Instant;

#[path = "resource.rs"]
mod resource;

const BOOKS: usize = 8;
const CHAPTERS: i32 = 8;
const READERS: usize = 16;
const WINDOW: Duration = Duration::from_secs(45);

struct Resource {
    cpu_ticks: u64,
    rss_kib: u64,
}

fn resources(pid: u32) -> Resource {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let fields: Vec<&str> = stat
        .rsplit_once(')')
        .unwrap()
        .1
        .split_whitespace()
        .collect();
    let cpu_ticks = fields[11].parse::<u64>().unwrap() + fields[12].parse::<u64>().unwrap();
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let rss_kib = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    Resource { cpu_ticks, rss_kib }
}

async fn query_pg(url: &str, statement: String) -> String {
    let url = url.to_owned();
    tokio::task::spawn_blocking(move || pg(&url, &statement))
        .await
        .unwrap()
}

struct Queue<'a> {
    url: &'a str,
    books: Vec<i64>,
    expected: i64,
}

impl Queue<'_> {
    fn book_ids(&self) -> String {
        self.books
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",")
    }

    async fn receipts(&self) -> i64 {
        query_pg(
            self.url,
            format!(
                "SELECT count(*) FROM chapter_tariff_transition_receipts WHERE book_id IN ({})",
                self.book_ids()
            ),
        )
        .await
        .parse()
        .unwrap()
    }

    async fn release(&self) {
        let changed: usize = query_pg(
            self.url,
            format!(
                "WITH released AS (
                   UPDATE book_paid_free_opening_slots
                   SET lease_expires_at=clock_timestamp()-interval '1 second'
                   WHERE book_id IN ({}) AND closed_at IS NULL AND policy_invalidated_at IS NULL
                   RETURNING book_id
                 ) SELECT count(*) FROM released",
                self.book_ids()
            ),
        )
        .await
        .parse()
        .unwrap();
        assert_eq!(changed, self.books.len());
    }
}

struct Phase {
    samples: Vec<u64>,
    elapsed_ms: u128,
    cpu_ticks: u64,
    peak_rss_kib: u64,
    drain_ms: Option<u128>,
    reads_during_drain: usize,
    infrastructure: resource::Report,
}

pub(super) async fn reads(
    http: reqwest::Client,
    origin: String,
    ids: [i64; 2],
    deadline: Instant,
    completed: Arc<AtomicUsize>,
    reader: usize,
) -> Vec<u64> {
    let mut samples = Vec::new();
    let mut next = reader % ids.len();
    while Instant::now() < deadline {
        let start = Instant::now();
        let response = http
            .get(format!(
                "{origin}/api/v1/chapters/{}/free-grant?format=source",
                ids[next]
            ))
            .header(header::ORIGIN, PUBLIC_ORIGIN)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.text().await.unwrap(),
            "Exact scheduled encrypted text"
        );
        samples.push(u64::try_from(start.elapsed().as_micros()).unwrap());
        completed.fetch_add(1, Ordering::SeqCst);
        next = (next + 1) % ids.len();
    }
    samples
}

async fn phase(
    url: &str,
    queue: &Queue<'_>,
    candidates: [&TariffCandidate; 2],
    active: bool,
    probe: &resource::Probe,
) -> Phase {
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let (cmd, origin) = command(url, active);
    let mut process = start(cmd, &origin, &http).await;
    for candidate in candidates {
        assert_body(&http, &origin, candidate).await;
    }
    assert_eq!(queue.receipts().await, 0);
    let ids = candidates.map(|candidate| candidate.pinned.chapter_id.get());
    let pid = process.0.id();
    let initial = resources(pid);
    let mut peak_rss_kib = initial.rss_kib;
    let mut infrastructure = resource::Window::start(probe, queue.url).await;
    let completed = Arc::new(AtomicUsize::new(0));
    let started = Instant::now();
    let deadline = started + WINDOW;
    let mut readers = tokio::task::JoinSet::new();
    for reader in 0..READERS {
        readers.spawn(reads(
            http.clone(),
            origin.clone(),
            ids,
            deadline,
            completed.clone(),
            reader,
        ));
    }

    let mut released = None;
    let mut drain_ms = None;
    let mut reads_during_drain = 0;
    let mut before_release = 0;
    let mut previous_receipts = 0;
    let mut observed_partial = false;
    while Instant::now() < deadline {
        process.alive();
        peak_rss_kib = peak_rss_kib.max(resources(pid).rss_kib);
        infrastructure.sample(probe);
        let receipts = queue.receipts().await;
        assert!(receipts >= previous_receipts && receipts <= queue.expected);
        previous_receipts = receipts;
        if active {
            if released.is_none() && completed.load(Ordering::SeqCst) >= READERS {
                assert_eq!(receipts, 0);
                before_release = completed.load(Ordering::SeqCst);
                released = Some(Instant::now());
                queue.release().await;
            }
            if released.is_some() && receipts > 0 && receipts < queue.expected {
                observed_partial = true;
            }
            if let Some(at) = released
                && receipts == queue.expected
                && drain_ms.is_none()
            {
                drain_ms = Some(at.elapsed().as_millis());
                reads_during_drain = completed.load(Ordering::SeqCst) - before_release;
            }
        } else {
            assert_eq!(receipts, 0);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let mut samples = Vec::new();
    while let Some(joined) = readers.join_next().await {
        samples.extend(joined.unwrap());
    }
    let elapsed_ms = started.elapsed().as_millis();
    let final_resource = resources(pid);
    peak_rss_kib = peak_rss_kib.max(final_resource.rss_kib);
    let infrastructure = infrastructure.finish(probe, queue.url).await;
    assert!(samples.len() >= READERS);
    assert_eq!(samples.len(), completed.load(Ordering::SeqCst));
    if active {
        assert!(
            observed_partial,
            "must observe actual partial queue progress"
        );
        assert!(
            drain_ms.is_some(),
            "queue must drain within the reader window"
        );
        assert!(
            reads_during_drain > 0,
            "reader responses must overlap the drain"
        );
        assert_eq!(queue.receipts().await, queue.expected);
    } else {
        assert_eq!(queue.receipts().await, 0);
    }
    samples.sort_unstable();
    process.stop().await;
    Phase {
        samples,
        elapsed_ms,
        cpu_ticks: final_resource.cpu_ticks - initial.cpu_ticks,
        peak_rss_kib,
        drain_ms,
        reads_during_drain,
        infrastructure,
    }
}

fn report(marker: &str, phase: &Phase) {
    let n = phase.samples.len();
    let percentile = |p: usize| phase.samples[(n * p).div_ceil(100) - 1];
    println!(
        "{marker} readers={READERS} requests={n} elapsed_ms={} p50_us={} p95_us={} p99_us={} max_us={} cpu_ticks={} peak_rss_kib={}",
        phase.elapsed_ms,
        percentile(50),
        percentile(95),
        percentile(99),
        phase.samples[n - 1],
        phase.cpu_ticks,
        phase.peak_rss_kib
    );
}

pub(super) async fn verify(
    stable: &Fixture<'_>,
    session: &str,
    storage: (&S3PrivateStore, &Arc<ContentKek>),
    candidates: [&TariffCandidate; 2],
) {
    let mut fixtures = Vec::new();
    let mut books = Vec::new();
    for index in 0..BOOKS {
        let fixture = super::super::cycle::fixture(
            stable.url,
            stable.owner,
            storage,
            &format!("reader-load-{index}"),
        )
        .await;
        let mut chapters = Vec::new();
        for number in 1..=CHAPTERS {
            chapters.push(publish(&fixture, storage.0, storage.1, number).await);
        }
        prepare_book(
            stable.url,
            &fixture.catalog,
            fixture.book,
            session,
            CHAPTERS,
        )
        .await;
        let held: i64 = query_pg(
            stable.url,
            format!(
                "WITH held AS (
                   UPDATE book_paid_free_opening_slots
                   SET lease_expires_at=clock_timestamp()+interval '10 minutes'
                   WHERE book_id={} AND closed_at IS NULL
                   RETURNING book_id
                 ) SELECT count(*) FROM held",
                fixture.book
            ),
        )
        .await
        .parse()
        .unwrap();
        assert_eq!(held, 1);
        assert_eq!(fixture.counters(), "8|0|f|0|0|8");
        books.push(fixture.book);
        fixtures.push((fixture, chapters));
    }
    let queue = Queue {
        url: stable.url,
        books,
        expected: i64::try_from(BOOKS).unwrap() * i64::from(CHAPTERS),
    };
    let probe = resource::Probe::discover();
    let baseline = phase(stable.url, &queue, candidates, false, &probe).await;
    let mixed = phase(stable.url, &queue, candidates, true, &probe).await;
    for (fixture, chapters) in &fixtures {
        assert_eq!(fixture.counters(), "0|8|t|8|0|8");
        for chapter in chapters {
            fixture.assert_opened(chapter).await;
        }
    }
    report("DROP_U_TARIFF_READER_BASELINE_OK", &baseline);
    report("DROP_U_TARIFF_READER_MIXED_OK", &mixed);
    baseline.infrastructure.print("baseline");
    mixed.infrastructure.print("mixed");
    println!(
        "DROP_U_TARIFF_READER_DRAIN_OK books={BOOKS} chapters={} drain_ms={} reader_responses_during_drain={}",
        queue.expected,
        mixed.drain_ms.unwrap(),
        mixed.reads_during_drain
    );
}
