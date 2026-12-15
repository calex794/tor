//! FUZZ-14A: real queue and finalizer with a bounded independent state model.
use super::{new_book, parse_text, PgAuthoring};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tor_books::services::{
    authoring::AuthorError,
    chapter_file_import::{fingerprint_for_mode, ChapterImportMode, ImportedChapter},
};
use tor_imports::{
    domain::{ChapterImportStatus, ImportJobsError},
    repositories::postgres::PgImportJobs,
};

const SEEDS: [u64; 4] = [
    0x544f_522d_494d_5030,
    0x9e37_79b9_7f4a_7c15,
    0xd1b5_4a32_d192_ed02,
    0x94d0_49bb_1331_11eb,
];

// Check original IDs, versions, content and pointer kinds, not only row count.
type ChapterFact = (i64, i32, String, i64, String, String, bool, bool);
type BatchFact = (String, Vec<u8>, i32);

struct Fixture {
    pool: PgPool,
    jobs: PgImportJobs,
    author: PgAuthoring,
    owner: i64,
    stranger: i64,
    book: i64,
    chapters: Vec<ChapterFact>,
    batches: Vec<BatchFact>,
}

impl Fixture {
    async fn new(pool: PgPool, tag: &str) -> Self {
        let owner = insert_user(&pool, &format!("owner-{tag}")).await;
        let stranger = insert_user(&pool, &format!("other-{tag}")).await;
        let author = PgAuthoring::new(pool.clone());
        let source = new_book(
            &format!("tor-ci:fuzz14:{tag}"),
            "ru",
            "Synthetic import state",
            &"A".repeat(43),
        )
        .unwrap();
        let book = author.create_owned_book(owner, &source).await.unwrap();
        Self {
            jobs: PgImportJobs::new(pool.clone()),
            pool,
            author,
            owner,
            stranger,
            book,
            chapters: Vec::new(),
            batches: Vec::new(),
        }
    }

    async fn chapter_facts(&self) -> Vec<ChapterFact> {
        sqlx::query_as(
            "SELECT c.id,c.chapter_no,c.title,v.id,v.body_markdown,c.visibility,
                    p.version_id IS NOT NULL,w.version_id IS NOT NULL
             FROM chapters c JOIN chapter_versions v ON v.chapter_id=c.id
             LEFT JOIN chapter_publications p ON p.chapter_id=c.id AND p.version_id=v.id
             LEFT JOIN chapter_working_drafts w ON w.chapter_id=c.id AND w.version_id=v.id
             WHERE c.book_id=$1 ORDER BY c.chapter_no,v.id",
        )
        .bind(self.book)
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }

    async fn verify_book(&self) {
        assert_eq!(self.chapter_facts().await, self.chapters);
        let batches: Vec<BatchFact> = sqlx::query_as(
            "SELECT command_key,content_sha256,chapter_count
             FROM chapter_import_batches WHERE book_id=$1 ORDER BY command_key",
        )
        .bind(self.book)
        .fetch_all(&self.pool)
        .await
        .unwrap();
        assert_eq!(batches, self.batches);
    }

    async fn accept_batch(&mut self, job: &Job) {
        let facts = self.chapter_facts().await;
        assert_eq!(facts.len(), self.chapters.len() + job.chapters.len());
        // All generated successful batches append higher numbers. No
        // existing chapter/version ID, body, title or pointer can change.
        assert_eq!(&facts[..self.chapters.len()], self.chapters.as_slice());
        for (row, chapter) in facts[self.chapters.len()..].iter().zip(&job.chapters) {
            assert!(row.0 > 0 && row.3 > 0);
            assert_eq!(row.1, chapter.number);
            assert_eq!(row.2, chapter.title);
            assert_eq!(row.4, chapter.body);
            match job.mode {
                ChapterImportMode::DraftBook => {
                    assert_eq!((row.5.as_str(), row.6, row.7), ("public", true, false));
                }
                ChapterImportMode::PublishedAppend => {
                    assert_eq!((row.5.as_str(), row.6, row.7), ("draft", false, true));
                }
            }
        }
        self.chapters = facts;
        self.batches.push((
            job.command.clone(),
            job.approved.to_vec(),
            i32::try_from(job.chapters.len()).unwrap(),
        ));
        self.batches.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        self.verify_book().await;
    }
}

async fn insert_user(pool: &PgPool, label: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES($1,'Synthetic importer','$argon2id$test') RETURNING id",
    )
    .bind(format!("{label}@example.invalid"))
    .fetch_one(pool)
    .await
    .unwrap()
}

struct Job {
    id: i64,
    mode: ChapterImportMode,
    command: String,
    key: String,
    hash: [u8; 32],
    size: i64,
    approved: [u8; 32],
    chapters: Vec<ImportedChapter>,
    trace: u128,
    status: &'static str,
    attempts: i32,
    epoch: i64,
    leased: bool,
    error: Option<&'static str>,
}

impl Job {
    async fn enqueue(
        f: &Fixture,
        mode: ChapterImportMode,
        letter: char,
        first: i32,
        seed: u64,
    ) -> Self {
        let count = 2 + i32::try_from(seed % 2).unwrap();
        let expected: Vec<_> = (0..count)
            .map(|n| ImportedChapter {
                number: first + n * 2,
                title: format!("Глава {}: Synthetic", first + n * 2),
                body: format!("Body {seed:016x} {n} 😀"),
            })
            .collect();
        let text: String = expected
            .iter()
            .map(|chapter| format!("{}\n{}\n", chapter.title, chapter.body))
            .collect();
        let chapters = parse_text("source.txt", &text).unwrap();
        assert_eq!(chapters, expected);
        let approved = fingerprint_for_mode(mode, f.book, &chapters);
        let command = letter.to_string().repeat(43);
        let key = format!("staging/chapters/{}/{}/{}", f.owner, f.book, command);
        let hash: [u8; 32] = Sha256::digest(text.as_bytes()).into();
        let size = i64::try_from(text.len()).unwrap();
        let trace = u128::from(seed) + 1;
        let published = mode == ChapterImportMode::PublishedAppend;
        let (id, created) = f
            .jobs
            .enqueue_verified_traced_mode(
                f.owner,
                f.book,
                &command,
                &key,
                "source.txt",
                &hash,
                size,
                &approved,
                count,
                Some(trace),
                published,
            )
            .await
            .unwrap();
        assert!(created);
        let job = Self {
            id,
            mode,
            command,
            key,
            hash,
            size,
            approved,
            chapters,
            trace,
            status: "queued",
            attempts: 0,
            epoch: 0,
            leased: false,
            error: None,
        };
        job.verify(f).await;
        job.replay(f).await;
        job
    }

    async fn replay(&self, f: &Fixture) {
        let count = i32::try_from(self.chapters.len()).unwrap();
        let published = self.mode == ChapterImportMode::PublishedAppend;
        assert_eq!(
            f.jobs
                .enqueue_verified_traced_mode(
                    f.owner,
                    f.book,
                    &self.command,
                    &self.key,
                    "source.txt",
                    &self.hash,
                    self.size,
                    &self.approved,
                    count,
                    Some(self.trace + 1),
                    published,
                )
                .await,
            Ok((self.id, false)),
        );
        let mut changed = self.hash;
        changed[0] ^= 1;
        assert_eq!(
            f.jobs
                .existing_for_command(
                    f.owner,
                    f.book,
                    &self.command,
                    "source.txt",
                    &changed,
                    self.size,
                    &self.approved,
                    count,
                )
                .await,
            Err(ImportJobsError::Conflict),
        );
        self.verify(f).await;
    }

    async fn verify(&self, f: &Fixture) {
        let status = ChapterImportStatus {
            status: self.status.into(),
            attempts: self.attempts,
            saved_count: if self.status == "succeeded" {
                i32::try_from(self.chapters.len()).unwrap()
            } else {
                0
            },
            error_code: self.error.map(str::to_owned),
        };
        assert_eq!(
            f.jobs
                .status_for_owner(f.owner, f.book, self.id)
                .await
                .unwrap(),
            Some(status.clone())
        );
        assert_eq!(
            f.jobs
                .status_for_owner(f.stranger, f.book, self.id)
                .await
                .unwrap(),
            None
        );
        let active = matches!(self.status, "queued" | "running");
        assert_eq!(
            f.jobs
                .latest_active_for_owner(f.owner, f.book)
                .await
                .unwrap(),
            active.then_some((self.id, status))
        );
        let row: (i64, bool, Vec<u8>, Vec<u8>, Vec<u8>) = sqlx::query_as(
            "SELECT lease_epoch,COALESCE(locked_until>now(),false),
                    source_sha256,approved_fingerprint,parent_trace_id
             FROM chapter_import_jobs WHERE id=$1",
        )
        .bind(self.id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert_eq!(
            row,
            (
                self.epoch,
                self.leased,
                self.hash.to_vec(),
                self.approved.to_vec(),
                self.trace.to_be_bytes().to_vec()
            )
        );
        f.verify_book().await;
    }

    async fn claim(&mut self, f: &Fixture) {
        let claim = f
            .jobs
            .claim_next()
            .await
            .unwrap()
            .expect("only this job runnable");
        self.attempts += 1;
        self.epoch += 1;
        self.status = "running";
        self.leased = true;
        assert_eq!(
            (claim.job_id, claim.book_id, claim.actor_id),
            (self.id, f.book, f.owner)
        );
        assert_eq!((claim.epoch, claim.attempts), (self.epoch, self.attempts));
        assert_eq!(claim.command_key, self.command);
        assert_eq!(claim.source_key, self.key);
        assert_eq!(claim.source_filename, "source.txt");
        assert_eq!(claim.source_sha256, self.hash);
        assert_eq!(claim.source_bytes, self.size);
        assert_eq!(claim.approved_fingerprint, self.approved);
        assert_eq!(
            claim.expected_chapter_count,
            i32::try_from(self.chapters.len()).unwrap()
        );
        assert_eq!(claim.parent_trace_id, Some(self.trace));
        self.verify(f).await;
    }

    async fn retry(&mut self, f: &Fixture) {
        assert!(f
            .jobs
            .fail_if_current(self.id, self.epoch, true, "temporary")
            .await
            .unwrap());
        self.status = "queued";
        self.leased = false;
        self.error = Some("temporary");
        self.verify(f).await;
        let changed = sqlx::query(
            "UPDATE chapter_import_jobs SET run_after=now()-interval '1 second'
             WHERE id=$1 AND status='queued' AND run_after>now()",
        )
        .bind(self.id)
        .execute(&f.pool)
        .await
        .unwrap();
        assert_eq!(changed.rows_affected(), 1);
    }

    async fn expire(&mut self, f: &Fixture) {
        let changed = sqlx::query(
            "UPDATE chapter_import_jobs SET locked_until=now()-interval '1 second'
             WHERE id=$1 AND status='running' AND lease_epoch=$2",
        )
        .bind(self.id)
        .bind(self.epoch)
        .execute(&f.pool)
        .await
        .unwrap();
        assert_eq!(changed.rows_affected(), 1);
        self.leased = false;
        self.verify(f).await;
    }

    async fn deny_epoch(&self, f: &Fixture, epoch: i64) {
        assert!(!f
            .jobs
            .fail_if_current(self.id, epoch, false, "stale")
            .await
            .unwrap());
        assert_eq!(
            f.author
                .complete_chapter_import_job(self.id, epoch, &self.chapters)
                .await,
            Err(AuthorError::Conflict)
        );
        self.verify(f).await;
    }

    async fn finish(&mut self, f: &mut Fixture) {
        assert_eq!(
            f.author
                .complete_chapter_import_job(self.id, self.epoch, &self.chapters)
                .await,
            Ok(self.chapters.len())
        );
        self.status = "succeeded";
        self.leased = false;
        self.error = None;
        f.accept_batch(self).await;
        self.verify(f).await;
        self.deny_epoch(f, self.epoch).await;
        self.replay(f).await;
    }

    async fn cancel(&mut self, f: &Fixture) {
        let previous = self.epoch;
        assert_eq!(
            f.jobs
                .cancel_source_for_owner(f.stranger, f.book, self.id)
                .await
                .unwrap(),
            None
        );
        self.verify(f).await;
        assert_eq!(
            f.jobs
                .cancel_source_for_owner(f.owner, f.book, self.id)
                .await
                .unwrap(),
            Some(self.key.clone())
        );
        self.status = "cancelled";
        self.leased = false;
        self.epoch += 1;
        self.verify(f).await;
        self.deny_epoch(f, previous).await;
        self.replay(f).await;
    }

    async fn reject_payload(&self, f: &Fixture) {
        let mut changed = self.chapters.clone();
        changed[0].body.push('x');
        assert_eq!(
            f.author
                .complete_chapter_import_job(self.id, self.epoch, &changed)
                .await,
            Err(AuthorError::Conflict)
        );
        self.verify(f).await;
    }

    async fn fail_conflict(&mut self, f: &Fixture) {
        assert_eq!(
            f.author
                .complete_chapter_import_job(self.id, self.epoch, &self.chapters)
                .await,
            Err(AuthorError::Conflict)
        );
        self.verify(f).await;
        assert!(f
            .jobs
            .fail_if_current(self.id, self.epoch, false, "import_conflict")
            .await
            .unwrap());
        self.status = "failed";
        self.leased = false;
        self.error = Some("import_conflict");
        self.verify(f).await;
        self.replay(f).await;
    }
}

async fn scenario(pool: PgPool, tag: &str, seed: u64) {
    let mut f = Fixture::new(pool, tag).await;
    let mut draft = Job::enqueue(&f, ChapterImportMode::DraftBook, 'B', 1, seed).await;
    draft.claim(&f).await;
    // The seed varies retry depth, generated body/number count, and terminal
    // branch. Every scenario has one real reclaim and one committed draft.
    for _ in 0..(seed >> 8) % 3 {
        let epoch = draft.epoch;
        draft.retry(&f).await;
        draft.claim(&f).await;
        draft.deny_epoch(&f, epoch).await;
    }
    let old = draft.epoch;
    draft.expire(&f).await;
    draft.deny_epoch(&f, old).await;
    draft.claim(&f).await;
    draft.deny_epoch(&f, old).await;
    draft.reject_payload(&f).await;
    draft.finish(&mut f).await;
    f.author.release_book(f.owner, f.book).await.unwrap();
    f.verify_book().await;

    // Public append must not replace an old number or partially write the
    // otherwise valid new chapters in the same rejected batch.
    let first = if seed % 4 == 2 { 1 } else { 10 };
    let mut append = Job::enqueue(&f, ChapterImportMode::PublishedAppend, 'C', first, seed).await;
    append.claim(&f).await;
    match seed % 4 {
        0 => append.finish(&mut f).await,
        1 => append.cancel(&f).await,
        2 => append.fail_conflict(&f).await,
        _ => {
            append.reject_payload(&f).await;
            append.finish(&mut f).await;
        }
    }
    draft.replay(&f).await;
    f.verify_book().await;
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn fuzz_14a_import_queue_state_sequences() {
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
            eprintln!("FUZZ-14A case={index} seed={seed:016x}");
            scenario(pool.clone(), &format!("fuzz14-{nonce}-{index}"), seed).await;
        }
    })
    .await
    .expect("bounded import lifecycle");
    pool.close().await;
    println!("FUZZ-14A_OK sequences=4 jobs=8");
}
