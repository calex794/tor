//! S023 B finalizer: lease fencing and cancellation share the chapter transaction.
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tor_books::{
    repositories::postgres::PgAuthoring,
    services::{
        authoring::{new_book, AuthorError},
        chapter_file_import::{fingerprint, parse_text},
    },
};

async fn insert_running_job(
    pool: &PgPool,
    actor: i64,
    book: i64,
    command_key: &str,
    filename: &str,
    text: &str,
    approved: &[u8; 32],
) -> i64 {
    let source_hash: [u8; 32] = Sha256::digest(text.as_bytes()).into();
    let source_key = format!("staging/chapters/{actor}/{book}/{command_key}");
    sqlx::query_scalar(
        "INSERT INTO chapter_import_jobs
         (book_id,actor_user_id,command_key,source_key,source_filename,
          source_sha256,source_bytes,approved_fingerprint,expected_chapter_count,
          status,lease_epoch,locked_until)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,1,'running',1,now()+INTERVAL '120 seconds')
         RETURNING id",
    )
    .bind(book)
    .bind(actor)
    .bind(command_key)
    .bind(source_key)
    .bind(filename)
    .bind(source_hash.as_slice())
    .bind(text.len() as i64)
    .bind(approved.as_slice())
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 /tor_ci"]
async fn s023_b_finalizer_fences_lease_and_cancel_atomically() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.ends_with("/tor_ci"), "no production database");
    let pool = PgPool::connect(&url).await.unwrap();
    let repo = PgAuthoring::new(pool.clone());
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let actor: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash,can_create_books)
         VALUES($1,'Importer','$argon2id$test',true) RETURNING id",
    )
    .bind(format!("s023-b-finalize-{nonce}@tor-ci.example"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let book = new_book(
        &format!("tor-ci:s023-b-finalize:{nonce}"),
        "ru",
        "Atomic import",
        &"b".repeat(43),
    )
    .unwrap();
    let book_id = repo.create_owned_book(actor, &book).await.unwrap();

    let first_text = "Глава 1: Первая\nТекст первой";
    let first_chapters = parse_text("first.txt", first_text).unwrap();
    let first_fingerprint = fingerprint(book_id, &first_chapters);
    let first_key = "c".repeat(43);
    let first_job = insert_running_job(
        &pool,
        actor,
        book_id,
        &first_key,
        "first.txt",
        first_text,
        &first_fingerprint,
    )
    .await;
    assert_eq!(
        repo.complete_chapter_import_job(first_job, 1, &first_chapters)
            .await,
        Ok(1)
    );
    assert_eq!(
        repo.import_draft_chapter_batch(actor, book_id, &first_key, &first_chapters)
            .await,
        Ok(1),
        "replaying the batch command cannot create a duplicate chapter"
    );

    // A replacement worker owns epoch 2. The old epoch must not write anything.
    let second_text = "Глава 2: Вторая\nТекст второй";
    let second_chapters = parse_text("second.txt", second_text).unwrap();
    let second_fingerprint = fingerprint(book_id, &second_chapters);
    let second_key = "d".repeat(43);
    let second_job = insert_running_job(
        &pool,
        actor,
        book_id,
        &second_key,
        "second.txt",
        second_text,
        &second_fingerprint,
    )
    .await;
    sqlx::query("UPDATE chapter_import_jobs SET lease_epoch=2 WHERE id=$1")
        .bind(second_job)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        repo.complete_chapter_import_job(second_job, 1, &second_chapters)
            .await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(
        repo.complete_chapter_import_job(second_job, 2, &second_chapters)
            .await,
        Ok(1)
    );

    // Cancellation and finalization race on the same job row. Exactly one wins.
    let third_text = "Глава 3: Третья\nТекст третьей";
    let third_chapters = parse_text("third.txt", third_text).unwrap();
    let third_fingerprint = fingerprint(book_id, &third_chapters);
    let third_key = "e".repeat(43);
    let third_job = insert_running_job(
        &pool,
        actor,
        book_id,
        &third_key,
        "third.txt",
        third_text,
        &third_fingerprint,
    )
    .await;
    let finalize = repo.complete_chapter_import_job(third_job, 1, &third_chapters);
    let cancel = sqlx::query(
        "UPDATE chapter_import_jobs SET status='cancelled',locked_until=NULL,
             lease_epoch=lease_epoch+1,finished_at=now(),updated_at=now()
         WHERE id=$1 AND status IN ('queued','running') RETURNING id",
    )
    .bind(third_job)
    .fetch_optional(&pool);
    let (completed, cancelled) = tokio::join!(finalize, cancel);
    let cancelled = cancelled.unwrap().is_some();
    let status: String = sqlx::query_scalar("SELECT status FROM chapter_import_jobs WHERE id=$1")
        .bind(third_job)
        .fetch_one(&pool)
        .await
        .unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM chapters WHERE book_id=$1")
        .bind(book_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    match (completed, cancelled, status.as_str(), count) {
        (Ok(1), false, "succeeded", 3) => {}
        (Err(AuthorError::Conflict), true, "cancelled", 2) => {}
        other => panic!("cancel/finalize was not atomic: {other:?}"),
    }
    // A worker with an already expired lease cannot enter finalization.
    let fourth_text = "Глава 4: Четвертая\nТекст четвертой";
    let fourth_chapters = parse_text("fourth.txt", fourth_text).unwrap();
    let fourth_job = insert_running_job(
        &pool,
        actor,
        book_id,
        &"f".repeat(43),
        "fourth.txt",
        fourth_text,
        &fingerprint(book_id, &fourth_chapters),
    )
    .await;
    sqlx::query("UPDATE chapter_import_jobs SET locked_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(fourth_job)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        repo.complete_chapter_import_job(fourth_job, 1, &fourth_chapters)
            .await,
        Err(AuthorError::Conflict)
    );

    // A reclaimed epoch gets a short live lease. Hold the book lock so
    // the finalizer acquires its job lock, passes admission, then waits.
    // Once that job row is locked, elapsed wall time alone cannot transfer
    // ownership or prevent the already-admitted atomic transaction.
    let mut blocker = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM books WHERE id=$1 FOR UPDATE")
        .bind(book_id)
        .execute(&mut *blocker)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE chapter_import_jobs SET lease_epoch=2,
             locked_until=clock_timestamp()+interval '5 seconds' WHERE id=$1",
    )
    .bind(fourth_job)
    .execute(&pool)
    .await
    .unwrap();
    let finalizer = PgAuthoring::new(pool.clone());
    let fourth = tokio::spawn(async move {
        finalizer
            .complete_chapter_import_job(fourth_job, 2, &fourth_chapters)
            .await
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let mut probe = pool.begin().await.unwrap();
            let available: Option<i64> = sqlx::query_scalar(
                "SELECT id FROM chapter_import_jobs WHERE id=$1 FOR UPDATE SKIP LOCKED",
            )
            .bind(fourth_job)
            .fetch_optional(&mut *probe)
            .await
            .unwrap();
            probe.rollback().await.unwrap();
            if available.is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("finalizer owns the job row before expiry");
    tokio::time::timeout(Duration::from_secs(7), async {
        loop {
            let elapsed: bool = sqlx::query_scalar(
                "SELECT locked_until<=clock_timestamp() FROM chapter_import_jobs WHERE id=$1",
            )
            .bind(fourth_job)
            .fetch_one(&pool)
            .await
            .unwrap();
            if elapsed {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("short lease elapsed during finalization");
    assert!(!fourth.is_finished());
    blocker.rollback().await.unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(10), fourth)
            .await
            .expect("finalizer must finish")
            .unwrap(),
        Ok(1)
    );
    let saved: (String, i64, i32) = sqlx::query_as(
        "SELECT status,lease_epoch,saved_count FROM chapter_import_jobs WHERE id=$1",
    )
    .bind(fourth_job)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(saved, ("succeeded".to_owned(), 2, 1));
    pool.close().await;
}

#[path = "authoring_pg/slot_fixture.rs"]
mod slot_fixture;

#[path = "chapter_import_job_finalize_pg/state_sequences.rs"]
mod state_sequences;
