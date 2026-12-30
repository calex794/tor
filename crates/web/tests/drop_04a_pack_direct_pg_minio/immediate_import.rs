//! S023 / DELAY: explicitly approved immediate PACK append.
use super::*;
use tor_books::services::chapter_file_import::{fingerprint_for_mode, ChapterImportMode};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable PostgreSQL18 + MinIO, never production"]
async fn immediate_pack_append_does_not_open_previous_delayed_chapter() {
    let url = env::var("TEST_DATABASE_URL").unwrap();
    let client = s3();
    let _ = client.create_bucket().bucket(BUCKET).send().await;
    let pool = PgCatalog::connect(&url).await.unwrap().pool().clone();
    let actor: i64 = pg(
        &url,
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES('drop-immediate-ci@tor.example','DROP immediate CI','$argon2id$test')
         RETURNING id",
    )
    .parse()
    .unwrap();
    let book: i64 = pg(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id)
         VALUES('ci:drop:immediate','ru','DROP immediate append','public',{actor})
         RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    pg(
        &url,
        &format!(
            "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
             VALUES({book},1,'Waiting','draft','free',0)"
        ),
    );
    let source = "Глава 2: Новая\nОткрытый текст\nГлава 3: Далее\nПродолжение";
    let filename = "immediate.txt";
    let chapters = parse_text(filename, source).unwrap();
    let key = "i".repeat(43);
    let input_key = format!("staging/chapters/{actor}/{book}/{key}");
    let source_hash: [u8; 32] = Sha256::digest(source.as_bytes()).into();
    client
        .put_object()
        .bucket(BUCKET)
        .key(&input_key)
        .body(ByteStream::from(source.as_bytes().to_vec()))
        .send()
        .await
        .unwrap();
    let approved = fingerprint_for_mode(ChapterImportMode::ImmediateAppend, book, &chapters);
    let (job_id, _) = PgImportJobs::new(pool.clone())
        .enqueue_verified_traced_mode(
            actor,
            book,
            &key,
            &input_key,
            filename,
            &source_hash,
            i64::try_from(source.len()).unwrap(),
            &approved,
            2,
            None,
            true,
        )
        .await
        .unwrap();
    pg(
        &url,
        &format!(
            "UPDATE chapter_import_jobs SET status='running',attempts=1,lease_epoch=1,
             locked_until=clock_timestamp()+interval '2 minutes' WHERE id={job_id}"
        ),
    );
    let claim = ChapterImportClaim {
        job_id,
        parent_trace_id: None,
        book_id: book,
        actor_id: actor,
        command_key: key,
        source_key: input_key,
        source_filename: filename.into(),
        source_sha256: source_hash.to_vec(),
        source_bytes: i64::try_from(source.len()).unwrap(),
        approved_fingerprint: approved.to_vec(),
        expected_chapter_count: 2,
        attempts: 1,
        epoch: 1,
    };
    let store = S3FreeChapterStore::new(client.clone(), BUCKET.into()).unwrap();
    let author =
        PgFreeAuthorPublisher::new(PgFreeS3Publication::new(pool.clone()), store, BUCKET.into())
            .unwrap();
    let writer = S3FreePackWriter::new(client.clone());
    let receipt = author
        .stage_direct_pack_only(&claim, &chapters, &writer)
        .await
        .unwrap();
    assert_eq!(
        pg(
            &url,
            &format!("SELECT count(*) FROM chapters WHERE book_id={book}")
        ),
        "1"
    );
    let proof = S3PackProofStore::new(client);
    for _ in 0..2 {
        assert_eq!(
            author
                .finalize_direct_pack_after_reproof(&claim, &chapters, &receipt, &proof)
                .await
                .unwrap(),
            2
        );
    }
    let states: Vec<(i32, bool, i64, i64)> = sqlx::query_as(
        "SELECT c.chapter_no,p.version_id IS NOT NULL,
                (SELECT count(*) FROM chapter_first_release_events e WHERE e.chapter_id=c.id),
                (SELECT count(*) FROM outbox_events o WHERE o.event_type='ChapterPublished'
                    AND o.aggregate_kind='chapter' AND o.aggregate_id=c.id)
         FROM chapters c LEFT JOIN chapter_publications p ON p.chapter_id=c.id
         WHERE c.book_id=$1 ORDER BY c.chapter_no",
    )
    .bind(book)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(states, [(1, false, 0, 0), (2, true, 1, 1), (3, true, 1, 1)]);
}
