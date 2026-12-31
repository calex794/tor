//! FUZZ-14A: real books finalizer with isolated queue-row fixtures.
use super::{new_book, parse_text, PgAuthoring};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tor_books::services::{
    authoring::AuthorError,
    chapter_file_import::{fingerprint_for_mode, ChapterImportMode, ImportedChapter},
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
    author: PgAuthoring,
    owner: i64,
    book: i64,
    chapters: Vec<ChapterFact>,
    batches: Vec<BatchFact>,
}

impl Fixture {
    async fn new(pool: PgPool, tag: &str) -> Self {
        let owner = insert_user(&pool, &format!("owner-{tag}")).await;
        let author = PgAuthoring::new(pool.clone());
        let source = new_book(
            &format!("tor-ci:fuzz14:{tag}"),
            "ru",
            &format!("Synthetic import state {tag}"),
            &"A".repeat(43),
        )
        .unwrap();
        let book = author.create_owned_book(owner, &source).await.unwrap();
        Self {
            pool,
            author,
            owner,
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
                ChapterImportMode::DraftBook | ChapterImportMode::ImmediateAppend => {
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
        "INSERT INTO users(email_normalized,display_name,password_hash,can_create_books)
         VALUES($1,'Synthetic importer','$argon2id$test',true) RETURNING id",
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
    approved: [u8; 32],
    chapters: Vec<ImportedChapter>,
    status: &'static str,
    epoch: i64,
    leased: bool,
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
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO chapter_import_jobs
             (book_id,actor_user_id,command_key,source_key,source_filename,
              source_sha256,source_bytes,approved_fingerprint,expected_chapter_count,
              status,lease_epoch,attempts,locked_until,parent_trace_id)
             VALUES ($1,$2,$3,$4,'source.txt',$5,$6,$7,$8,
                     'running',1,1,now()+interval '120 seconds',$9)
             RETURNING id",
        )
        .bind(f.book)
        .bind(f.owner)
        .bind(&command)
        .bind(&key)
        .bind(hash.as_slice())
        .bind(size)
        .bind(approved.as_slice())
        .bind(count)
        .bind(trace.to_be_bytes().to_vec())
        .fetch_one(&f.pool)
        .await
        .unwrap();
        let job = Self {
            id,
            mode,
            command,
            approved,
            chapters,
            status: "running",
            epoch: 1,
            leased: true,
        };
        job.verify(f).await;
        job
    }

    async fn verify(&self, f: &Fixture) {
        let expected_count = if self.status == "succeeded" {
            i32::try_from(self.chapters.len()).unwrap()
        } else {
            0
        };
        let row: (String, i64, bool, i32, Vec<u8>) = sqlx::query_as(
            "SELECT status,lease_epoch,COALESCE(locked_until>now(),false),
                    saved_count,approved_fingerprint
             FROM chapter_import_jobs WHERE id=$1",
        )
        .bind(self.id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert_eq!(
            row,
            (
                self.status.to_owned(),
                self.epoch,
                self.leased,
                expected_count,
                self.approved.to_vec()
            )
        );
        f.verify_book().await;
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
        f.accept_batch(self).await;
        self.verify(f).await;
        self.deny_epoch(f, self.epoch).await;
    }

    async fn reclaim_fixture(&mut self, f: &Fixture) {
        let previous = self.epoch;
        let changed = sqlx::query(
            "UPDATE chapter_import_jobs SET lease_epoch=lease_epoch+1,
                 attempts=attempts+1,locked_until=now()+interval '120 seconds'
             WHERE id=$1 AND status='running' AND lease_epoch=$2 AND locked_until<=now()",
        )
        .bind(self.id)
        .bind(previous)
        .execute(&f.pool)
        .await
        .unwrap();
        assert_eq!(changed.rows_affected(), 1);
        self.epoch += 1;
        self.leased = true;
        self.verify(f).await;
        self.deny_epoch(f, previous).await;
    }

    async fn cancel_fixture(&mut self, f: &Fixture) {
        let previous = self.epoch;
        let changed = sqlx::query(
            "UPDATE chapter_import_jobs SET status='cancelled',locked_until=NULL,
                 lease_epoch=lease_epoch+1,finished_at=now(),updated_at=now()
             WHERE id=$1 AND status='running' AND lease_epoch=$2",
        )
        .bind(self.id)
        .bind(previous)
        .execute(&f.pool)
        .await
        .unwrap();
        assert_eq!(changed.rows_affected(), 1);
        self.status = "cancelled";
        self.leased = false;
        self.epoch += 1;
        self.verify(f).await;
        self.deny_epoch(f, previous).await;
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

    async fn reject_overlap(&self, f: &Fixture) {
        assert_eq!(
            f.author
                .complete_chapter_import_job(self.id, self.epoch, &self.chapters)
                .await,
            Err(AuthorError::Conflict)
        );
        self.verify(f).await;
    }
}

async fn scenario(pool: PgPool, tag: &str, seed: u64) {
    let mut f = Fixture::new(pool, tag).await;
    let mut draft = Job::enqueue(&f, ChapterImportMode::DraftBook, 'B', 1, seed).await;
    let old = draft.epoch;
    draft.expire(&f).await;
    draft.deny_epoch(&f, old).await;
    draft.reclaim_fixture(&f).await;
    draft.reject_payload(&f).await;
    draft.finish(&mut f).await;
    assert_eq!(
        f.author.release_book(f.owner, f.book).await,
        Err(AuthorError::Conflict)
    );
    super::slot_fixture::approve_book(&f.pool, f.book).await;
    f.verify_book().await;

    // Public append must not replace an old number or partially write the
    // otherwise valid new chapters in the same rejected batch.
    let first = if seed % 4 == 2 { 1 } else { 10 };
    let mut append = Job::enqueue(&f, ChapterImportMode::PublishedAppend, 'C', first, seed).await;
    match seed % 4 {
        0 => append.finish(&mut f).await,
        1 => append.cancel_fixture(&f).await,
        2 => {
            append.reject_overlap(&f).await;
            append.cancel_fixture(&f).await;
        }
        _ => {
            append.reject_payload(&f).await;
            append.finish(&mut f).await;
        }
    }
    draft.deny_epoch(&f, draft.epoch).await;
    f.verify_book().await;
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn fuzz_14a_import_finalizer_state_sequences() {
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
    println!("FUZZ-14A_FINALIZER_OK sequences=4 jobs=8");
}
