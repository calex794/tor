//! FUZZ-14A: generated retry/lease sequences in the G-owned PG contour.
use super::{insert_draft_book, insert_user, PgImportJobs, PgPool};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SEEDS: [u64; 4] = [
    0x544f_522d_494d_5030,
    0x9e37_79b9_7f4a_7c15,
    0xd1b5_4a32_d192_ed02,
    0x94d0_49bb_1331_11eb,
];

struct Fixture {
    pool: PgPool,
    jobs: PgImportJobs,
    owner: i64,
    stranger: i64,
    book: i64,
    job: i64,
    key: String,
    hash: [u8; 32],
    fingerprint: [u8; 32],
    trace: u128,
}

impl Fixture {
    async fn new(pool: PgPool, tag: &str, seed: u64) -> Self {
        let owner = insert_user(
            &pool,
            format!("fuzz14-queue-owner-{tag}@example.invalid"),
            "Owner",
        )
        .await;
        let stranger = insert_user(
            &pool,
            format!("fuzz14-queue-other-{tag}@example.invalid"),
            "Other",
        )
        .await;
        let book = insert_draft_book(&pool, owner, format!("tor-ci:fuzz14-queue:{tag}")).await;
        let jobs = PgImportJobs::new(pool.clone());
        let command = "K".repeat(43);
        let key = format!("staging/chapters/{owner}/{book}/{command}");
        let hash = std::array::from_fn(|i| seed.to_be_bytes()[i % 8]);
        let fingerprint = hash.map(|byte| byte ^ 0x5a);
        let trace = u128::from(seed) + 1;
        let (job, created) = jobs
            .enqueue_verified_traced_mode(
                owner,
                book,
                &command,
                &key,
                "source.txt",
                &hash,
                100,
                &fingerprint,
                2,
                Some(trace),
                false,
            )
            .await
            .unwrap();
        assert!(created);
        Self {
            pool,
            jobs,
            owner,
            stranger,
            book,
            job,
            key,
            hash,
            fingerprint,
            trace,
        }
    }

    async fn verify(&self, status: &str, attempts: i32, epoch: i64, leased: bool) {
        let row = self
            .jobs
            .status_for_owner(self.owner, self.book, self.job)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.status, status);
        assert_eq!(row.attempts, attempts);
        assert_eq!(row.saved_count, 0);
        assert_eq!(
            self.jobs
                .status_for_owner(self.stranger, self.book, self.job)
                .await
                .unwrap(),
            None
        );
        let facts: (i64, bool, Vec<u8>, Vec<u8>, Vec<u8>) = sqlx::query_as(
            "SELECT lease_epoch,COALESCE(locked_until>now(),false),
                    source_sha256,approved_fingerprint,parent_trace_id
             FROM chapter_import_jobs WHERE id=$1",
        )
        .bind(self.job)
        .fetch_one(&self.pool)
        .await
        .unwrap();
        assert_eq!(
            facts,
            (
                epoch,
                leased,
                self.hash.to_vec(),
                self.fingerprint.to_vec(),
                self.trace.to_be_bytes().to_vec()
            )
        );
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM chapters WHERE book_id=$1")
            .bind(self.book)
            .fetch_one(&self.pool)
            .await
            .unwrap();
        assert_eq!(count, 0);
    }

    async fn claim(&self, attempts: i32, epoch: i64) {
        let claim = self
            .jobs
            .claim_next()
            .await
            .unwrap()
            .expect("runnable fixture");
        assert_eq!(
            (claim.job_id, claim.book_id, claim.actor_id),
            (self.job, self.book, self.owner)
        );
        assert_eq!((claim.attempts, claim.epoch), (attempts, epoch));
        assert_eq!(claim.source_key, self.key);
        assert_eq!(claim.source_sha256, self.hash);
        assert_eq!(claim.approved_fingerprint, self.fingerprint);
        assert_eq!(claim.parent_trace_id, Some(self.trace));
        self.verify("running", attempts, epoch, true).await;
    }

    async fn stale(&self, epoch: i64) {
        assert!(!self
            .jobs
            .fail_if_current(self.job, epoch, false, "stale")
            .await
            .unwrap());
    }
}

async fn scenario(pool: PgPool, tag: &str, seed: u64) {
    let f = Fixture::new(pool, tag, seed).await;
    f.verify("queued", 0, 0, false).await;
    let mut attempts = 1;
    let mut epoch = 1;
    f.claim(attempts, epoch).await;
    for _ in 0..(seed >> 8) % 3 {
        assert!(f
            .jobs
            .fail_if_current(f.job, epoch, true, "temporary")
            .await
            .unwrap());
        f.verify("queued", attempts, epoch, false).await;
        sqlx::query(
            "UPDATE chapter_import_jobs SET run_after=now()-interval '1 second' WHERE id=$1",
        )
        .bind(f.job)
        .execute(&f.pool)
        .await
        .unwrap();
        attempts += 1;
        epoch += 1;
        f.claim(attempts, epoch).await;
        f.stale(epoch - 1).await;
    }
    sqlx::query(
        "UPDATE chapter_import_jobs SET locked_until=now()-interval '1 second' WHERE id=$1",
    )
    .bind(f.job)
    .execute(&f.pool)
    .await
    .unwrap();
    f.verify("running", attempts, epoch, false).await;
    f.stale(epoch).await;
    attempts += 1;
    epoch += 1;
    f.claim(attempts, epoch).await;
    f.stale(epoch - 1).await;
    assert_eq!(
        f.jobs
            .cancel_source_for_owner(f.stranger, f.book, f.job)
            .await
            .unwrap(),
        None
    );
    if seed.is_multiple_of(2) {
        assert_eq!(
            f.jobs
                .cancel_source_for_owner(f.owner, f.book, f.job)
                .await
                .unwrap()
                .map(|source| (source.key, source.filename, source.sha256, source.bytes)),
            Some((f.key.clone(), "source.txt".to_owned(), f.hash.to_vec(), 100))
        );
        f.verify("cancelled", attempts, epoch + 1, false).await;
    } else {
        assert!(f
            .jobs
            .fail_if_current(f.job, epoch, false, "import_conflict")
            .await
            .unwrap());
        f.verify("failed", attempts, epoch, false).await;
    }
    f.stale(epoch).await;
    assert_eq!(
        f.jobs
            .latest_active_for_owner(f.owner, f.book)
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn fuzz_14a_queue_state_sequences() {
    let url = std::env::var("TEST_DATABASE_URL").expect("disposable PostgreSQL required");
    assert!(
        url == "postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci",
        "refuse every non-fixture database"
    );
    let pool = PgPool::connect(&url).await.unwrap();
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    tokio::time::timeout(Duration::from_secs(60), async {
        for (index, seed) in SEEDS.into_iter().enumerate() {
            eprintln!("FUZZ-14A queue case={index} seed={seed:016x}");
            scenario(pool.clone(), &format!("{nonce}-{index}"), seed).await;
        }
    })
    .await
    .expect("bounded queue lifecycle");
    pool.close().await;
    println!("FUZZ-14A_QUEUE_OK sequences=4 jobs=4");
}
