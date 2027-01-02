//! Real PG fixture: a never-public URL cannot enter the notification queue.
use sqlx::PgPool;
use tor_search::{
    domain::{
        indexnow::{IndexNowPath, IndexNowResponse, IndexNowScope},
        seo_urls::{CatalogTopic, CatalogTopicKind},
    },
    repositories::seo_chapter_evidence::SeoDeliveryEvidence,
    services::indexnow::{dispatch_one, IndexNowTransport},
    PgSearch, SearchError,
};

struct MockProvider {
    response: IndexNowResponse,
    calls: std::sync::Mutex<Vec<Vec<IndexNowPath>>>,
}

#[async_trait::async_trait]
impl IndexNowTransport for MockProvider {
    async fn submit(&self, paths: &[IndexNowPath]) -> Result<IndexNowResponse, SearchError> {
        self.calls.lock().unwrap().push(paths.to_vec());
        Ok(self.response)
    }
}

#[tokio::test]
#[ignore = "requires isolated tor_ci PostgreSQL and migrations"]
async fn seo_scale_indexnow_live_gate_and_stale_claim() {
    let url = std::env::var("TEST_DATABASE_URL").expect("test database URL");
    let pool = PgPool::connect(&url).await.unwrap();
    let db: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(db, "tor_ci");

    let book: i64 = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level)
         VALUES('ci:indexnow:'||gen_random_uuid()::text,'ru','IndexNow fixture','public','basic')
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let path = IndexNowPath::parse(&format!("/books/{book}")).unwrap();
    let search = PgSearch::new(pool.clone());
    let scope = IndexNowScope::new(true, None, false).unwrap();
    let empty = search.indexnow_diagnostics().await.unwrap();
    assert_eq!(empty.pending_capped, 0);
    assert_eq!(empty.due_capped, 0);
    assert!(empty.oldest_due_seconds.is_none());
    let epoch = search.indexnow_acquire_sender().await.unwrap().unwrap();
    assert!(search.indexnow_acquire_sender().await.unwrap().is_none());
    assert!(search.indexnow_pause_hour().await.unwrap());
    assert!(search.indexnow_sender_current(epoch).await.unwrap());
    assert!(!search
        .indexnow_observe_public(&path, 1, [1; 32], None, true)
        .await
        .unwrap());
    assert!(!search.indexnow_withdraw(&path, 1).await.unwrap());
    let chapter: i64 = sqlx::query_scalar(
        "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level)
         VALUES($1,1,'SEO','public','free') RETURNING id",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    let version: i64 = sqlx::query_scalar(
        "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
         VALUES($1,1,'IndexNow fixture text') RETURNING id",
    )
    .bind(chapter)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO chapter_publications(chapter_id,version_id) VALUES($1,$2)")
        .bind(chapter)
        .bind(version)
        .execute(&pool)
        .await
        .unwrap();

    assert_eq!(
        search.advance_seo_monitor(0).await,
        Err(SearchError::Invalid)
    );
    for _ in 0..100 {
        if search.advance_seo_monitor(11180).await.unwrap() {
            break;
        }
    }
    let disconnected = PgPool::connect(&url).await.unwrap();
    disconnected.close().await;
    let unavailable = PgSearch::new(disconnected);
    assert!(unavailable.advance_seo_monitor(11180).await.is_err());
    assert!(unavailable.seo_passes().await.is_err());
    let passes = PgSearch::new(pool.clone()).seo_passes().await.unwrap();
    let pass = passes.iter().find(|p| p.slot == 1).unwrap();
    assert!(pass.published > 0 && pass.free > 0 && pass.book_candidates > 0);
    assert!(pass.verified <= pass.eligible && pass.eligible <= pass.guest_full);
    assert!(!search.advance_seo_monitor(11180).await.unwrap());
    assert!(search
        .indexnow_observe_public(&path, 1, [1; 32], None, false)
        .await
        .unwrap());
    assert!(search
        .indexnow_claim(scope, epoch, 1)
        .await
        .unwrap()
        .is_empty());
    assert!(search
        .indexnow_observe_public(&path, 1, [2; 32], None, true)
        .await
        .unwrap());
    assert!(!search
        .indexnow_observe_public(&path, 1, [2; 32], None, true)
        .await
        .unwrap());
    let claim = search
        .indexnow_claim(scope, epoch, 1)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(claim.path, path);
    assert!(search
        .indexnow_claim_current(&claim, scope, epoch)
        .await
        .unwrap());
    assert!(search
        .indexnow_claim(scope, epoch, 1)
        .await
        .unwrap()
        .is_empty());

    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    assert!(!search
        .indexnow_claim_current(&claim, scope, epoch)
        .await
        .unwrap());
    assert!(search.indexnow_withdraw(&path, 1).await.unwrap());
    assert!(!search.indexnow_finish(&claim, None).await.unwrap());
    let withdrawal = search
        .indexnow_claim(scope, epoch, 1)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(withdrawal.path, path);
    assert!(!withdrawal.public);
    assert!(search
        .indexnow_claim_current(&withdrawal, scope, epoch)
        .await
        .unwrap());
    assert!(search
        .indexnow_finish(&withdrawal, Some(120))
        .await
        .unwrap());
    assert!(search
        .indexnow_claim(scope, epoch, 1)
        .await
        .unwrap()
        .is_empty());
    assert!(!search.indexnow_finish(&withdrawal, None).await.unwrap());
    assert!(search
        .indexnow_release_sender(epoch, 30, None)
        .await
        .unwrap());
    assert!(
        search
            .indexnow_diagnostics()
            .await
            .unwrap()
            .sender_pause_seconds
            > 3500
    );

    // Restore the book through an authoritative state transition. The queue
    // has a new revision; a provider retry must pause every due batch.
    sqlx::query("UPDATE books SET admin_hold=false WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    assert!(search
        .indexnow_observe_public(&path, 1, [2; 32], None, true)
        .await
        .unwrap());
    sqlx::query("UPDATE seo_indexnow_sender SET next_attempt_at=now() WHERE singleton")
        .execute(&pool)
        .await
        .unwrap();
    let provider = MockProvider {
        response: IndexNowResponse::RetryAfter {
            seconds: 60,
            status: Some(429),
        },
        calls: Default::default(),
    };
    assert_eq!(
        dispatch_one(&search, &provider, IndexNowScope::default())
            .await
            .unwrap()
            .submitted,
        0
    );
    let report = dispatch_one(&search, &provider, scope).await.unwrap();
    assert_eq!(report.submitted, 1);
    assert_eq!(report.settled, 1);
    assert_eq!(
        provider.calls.lock().unwrap().as_slice(),
        &[vec![path.clone()]]
    );
    assert!(search.indexnow_acquire_sender().await.unwrap().is_none());
    let status: i32 =
        sqlx::query_scalar("SELECT last_http_status FROM seo_indexnow_sender WHERE singleton")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, 429);
    let diagnostics = search.indexnow_diagnostics().await.unwrap();
    assert_eq!(diagnostics.pending_capped, 1);
    assert_eq!(diagnostics.due_capped, 0);
    assert_eq!(diagnostics.last_http_status, Some(429));
    assert_eq!(diagnostics.last_outcome.as_deref(), Some("retry"));
    assert!(diagnostics.sender_pause_seconds > 0);
    assert_eq!(
        dispatch_one(&search, &provider, scope)
            .await
            .unwrap()
            .submitted,
        0
    );

    check_sender_resilience(&pool, &search, scope, &path, &provider).await;

    // Simulate elapsed cooldown on the isolated DB; a real accepted response
    // clears only its exact revision, and does not imply search indexing.
    sqlx::query("UPDATE seo_indexnow_sender SET next_attempt_at=now() WHERE singleton")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE seo_indexnow_urls SET next_attempt_at=now() WHERE path=$1")
        .bind(path.as_str())
        .execute(&pool)
        .await
        .unwrap();
    let accepted = MockProvider {
        response: IndexNowResponse::Accepted,
        calls: Default::default(),
    };
    let report = dispatch_one(&search, &accepted, scope).await.unwrap();
    assert_eq!(report.submitted, 1);
    assert_eq!(report.settled, 1);
    let pending: bool = sqlx::query_scalar("SELECT pending FROM seo_indexnow_urls WHERE path=$1")
        .bind(path.as_str())
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!pending);
    assert_eq!(streak(&pool).await, 0);
    assert!(!search
        .indexnow_release_sender(epoch, 30, None)
        .await
        .unwrap());
    check_uncertain_submission(&pool, &search, scope, &path).await;

    sqlx::query("DELETE FROM seo_indexnow_urls WHERE path=$1")
        .bind(path.as_str())
        .execute(&pool)
        .await
        .unwrap();
    // Pin the book repair range to this fixture, rather than altering the
    // visibility or notification state of other disposable test books.
    sqlx::query(
        "INSERT INTO seo_indexnow_checkpoint(family,after_id,through_id)
         VALUES('book',$1-1,$1)
         ON CONFLICT(family) DO UPDATE SET after_id=$1-1,through_id=$1",
    )
    .bind(book)
    .execute(&pool)
    .await
    .unwrap();
    let baseline = search
        .indexnow_reconcile_books(scope)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((baseline.changed, baseline.withdrawn), (1, 0));
    let bucket = u32::try_from((book - 1) / 10_000).unwrap();
    let row = search
        .seo_public_books_with_lastmod_in_bucket(bucket)
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.id == book as u64)
        .unwrap();
    assert!(row.last_modified_epoch.is_some());
    let before: String = sqlx::query_scalar(
        "SELECT public.seo_book_lastmod(id,seo_book_metadata_changed_at)::text
         FROM books WHERE id=$1",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE books SET description=description WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    let after: String = sqlx::query_scalar(
        "SELECT public.seo_book_lastmod(id,seo_book_metadata_changed_at)::text
         FROM books WHERE id=$1",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(before, after);
    sqlx::query("UPDATE books SET description='Edited public annotation' WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE seo_indexnow_checkpoint SET after_id=$1-1,through_id=$1
         WHERE family='book'",
    )
    .bind(book)
    .execute(&pool)
    .await
    .unwrap();
    let changed = search
        .indexnow_reconcile_books(scope)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((changed.changed, changed.withdrawn), (1, 0));
    sqlx::query("UPDATE chapters SET admin_hold=true WHERE id=$1")
        .bind(chapter)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE seo_indexnow_checkpoint SET after_id=$1-1,through_id=$1
         WHERE family='book'",
    )
    .bind(book)
    .execute(&pool)
    .await
    .unwrap();
    let withdrawn = search
        .indexnow_reconcile_books(scope)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((withdrawn.changed, withdrawn.withdrawn), (0, 1));
    assert!(!search
        .seo_public_books_with_lastmod_in_bucket(bucket)
        .await
        .unwrap()
        .iter()
        .any(|row| row.id == book as u64));
    sqlx::query("DELETE FROM seo_indexnow_checkpoint WHERE family='book'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM seo_indexnow_urls WHERE path=$1")
        .bind(path.as_str())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM chapter_publications WHERE chapter_id=$1")
        .bind(chapter)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM chapter_versions WHERE id=$1")
        .bind(version)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM chapters WHERE id=$1")
        .bind(chapter)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM books WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    // The global sender fixture must stay serialized with its earlier checks.
    check_batched_dispatch(&pool, &search).await;
}

async fn streak(pool: &PgPool) -> i32 {
    sqlx::query_scalar("SELECT rate_limit_streak FROM seo_indexnow_sender WHERE singleton")
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn elapsed(pool: &PgPool) {
    // Only the disposable fixture simulates time; production never bypasses
    // a provider deadline.
    sqlx::query("UPDATE seo_indexnow_sender SET next_attempt_at=now() WHERE singleton")
        .execute(pool)
        .await
        .unwrap();
}

async fn check_sender_resilience(
    pool: &PgPool,
    search: &PgSearch,
    scope: IndexNowScope,
    first: &IndexNowPath,
    provider: &MockProvider,
) {
    assert_eq!(streak(pool).await, 1);
    // Keep the first URL deferred so the next 429 comes from a distinct,
    // freshly observed URL with only one attempt.
    sqlx::query(
        "UPDATE seo_indexnow_urls SET next_attempt_at=now()+interval '1 day' WHERE path=$1",
    )
    .bind(first.as_str())
    .execute(pool)
    .await
    .unwrap();
    elapsed(pool).await;
    assert_eq!(
        dispatch_one(search, provider, scope).await.unwrap().claimed,
        0
    );
    assert_eq!(streak(pool).await, 1);
    assert_eq!(
        search
            .indexnow_diagnostics()
            .await
            .unwrap()
            .last_http_status,
        Some(429)
    );

    let book: i64 = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level)
         VALUES('ci:indexnow:resilience:'||gen_random_uuid()::text,'ru','Retry fixture','public','basic')
         RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let chapter: i64 = sqlx::query_scalar(
        "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level)
         VALUES($1,1,'SEO','public','free') RETURNING id",
    )
    .bind(book)
    .fetch_one(pool)
    .await
    .unwrap();
    let version: i64 = sqlx::query_scalar(
        "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
         VALUES($1,1,'Retry fixture text') RETURNING id",
    )
    .bind(chapter)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO chapter_publications(chapter_id,version_id) VALUES($1,$2)")
        .bind(chapter)
        .bind(version)
        .execute(pool)
        .await
        .unwrap();
    let path = IndexNowPath::parse(&format!("/books/{book}")).unwrap();
    assert!(search
        .indexnow_observe_public(&path, 1, [1; 32], None, true)
        .await
        .unwrap());
    elapsed(pool).await;
    let reopened = PgPool::connect(&std::env::var("TEST_DATABASE_URL").unwrap())
        .await
        .unwrap();
    let restart = PgSearch::new(reopened.clone());
    let report = dispatch_one(&restart, provider, scope).await.unwrap();
    assert_eq!(
        (report.claimed, report.submitted, report.settled),
        (1, 1, 1)
    );
    assert_eq!(
        provider.calls.lock().unwrap().as_slice(),
        &[vec![first.clone()], vec![path.clone()]]
    );
    let attempts: i64 = sqlx::query_scalar("SELECT attempts FROM seo_indexnow_urls WHERE path=$1")
        .bind(path.as_str())
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(attempts, 1);
    assert_eq!(streak(pool).await, 2);
    assert!(
        restart
            .indexnow_diagnostics()
            .await
            .unwrap()
            .sender_pause_seconds
            >= 110
    );
    assert!(search.indexnow_acquire_sender().await.unwrap().is_none());

    // A new revision resets URL attempts, but cannot reset a global streak.
    // Exercise both a real 48-hour header and an overflowing numeric header.
    for (fingerprint, seconds, expected) in [(2, 172_800, 172_790), (3, u64::MAX, i64::MAX)] {
        assert!(search
            .indexnow_observe_public(&path, 1, [fingerprint; 32], None, true)
            .await
            .unwrap());
        elapsed(pool).await;
        let limited = MockProvider {
            response: IndexNowResponse::RetryAfter {
                seconds,
                status: Some(429),
            },
            calls: Default::default(),
        };
        let report = dispatch_one(&restart, &limited, scope).await.unwrap();
        assert_eq!((report.submitted, report.settled), (1, 1));
        assert!(
            search
                .indexnow_diagnostics()
                .await
                .unwrap()
                .sender_pause_seconds
                >= expected
        );
        assert!(search.indexnow_pause_hour().await.unwrap());
        assert!(
            search
                .indexnow_diagnostics()
                .await
                .unwrap()
                .sender_pause_seconds
                >= expected
        );
        assert!(search.indexnow_acquire_sender().await.unwrap().is_none());
    }
    assert_eq!(streak(pool).await, 4);
    // The global hold is independent of the bounded per-URL retry.
    let bounded: bool = sqlx::query_scalar(
        "SELECT next_attempt_at<=now()+interval '1 day' FROM seo_indexnow_urls WHERE path=$1",
    )
    .bind(path.as_str())
    .fetch_one(pool)
    .await
    .unwrap();
    assert!(bounded);

    sqlx::query("DELETE FROM seo_indexnow_urls WHERE path=$1")
        .bind(path.as_str())
        .execute(pool)
        .await
        .unwrap();
    for (statement, id) in [
        (
            "DELETE FROM chapter_publications WHERE chapter_id=$1",
            chapter,
        ),
        ("DELETE FROM chapter_versions WHERE id=$1", version),
        ("DELETE FROM chapters WHERE id=$1", chapter),
        ("DELETE FROM books WHERE id=$1", book),
    ] {
        sqlx::query(statement).bind(id).execute(pool).await.unwrap();
    }
    reopened.close().await;
}

async fn check_uncertain_submission(
    pool: &PgPool,
    search: &PgSearch,
    scope: IndexNowScope,
    path: &IndexNowPath,
) {
    struct Interrupted(std::sync::Arc<tokio::sync::Notify>);

    #[async_trait::async_trait]
    impl IndexNowTransport for Interrupted {
        async fn submit(&self, _: &[IndexNowPath]) -> Result<IndexNowResponse, SearchError> {
            self.0.notify_one();
            std::future::pending().await
        }
    }

    struct NotReady;
    #[async_trait::async_trait]
    impl IndexNowTransport for NotReady {
        async fn preflight(&self) -> bool {
            false
        }

        async fn submit(&self, _: &[IndexNowPath]) -> Result<IndexNowResponse, SearchError> {
            panic!("preflight failure must not submit")
        }
    }

    // Only the disposable fixture simulates elapsed lease and retry deadlines.
    async fn due(pool: &PgPool, path: &IndexNowPath) {
        sqlx::query(
            "UPDATE seo_indexnow_sender SET next_attempt_at=now(),
             manual_pause_until='-infinity',lease_until=now()-interval '1 second'
             WHERE singleton",
        )
        .execute(pool)
        .await
        .unwrap();
        sqlx::query(
            "UPDATE seo_indexnow_urls SET lease_until=NULL,next_attempt_at=now() WHERE path=$1",
        )
        .bind(path.as_str())
        .execute(pool)
        .await
        .unwrap();
    }

    assert!(search
        .indexnow_observe_public(path, 1, [9; 32], None, true)
        .await
        .unwrap());
    due(pool, path).await;
    let entered = std::sync::Arc::new(tokio::sync::Notify::new());
    let transport = Interrupted(entered.clone());
    let other = PgSearch::new(pool.clone());
    let task = tokio::spawn(async move { dispatch_one(&other, &transport, scope).await });
    tokio::time::timeout(std::time::Duration::from_secs(10), entered.notified())
        .await
        .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());

    let epoch: i64 = sqlx::query_scalar(
        "SELECT lease_epoch FROM seo_indexnow_sender WHERE singleton AND dispatch_pending",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert!(!search.indexnow_begin_submission(epoch).await.unwrap());
    assert!(!search
        .indexnow_release_sender(epoch, 30, None)
        .await
        .unwrap());
    due(pool, path).await;
    let reopened = PgPool::connect(&std::env::var("TEST_DATABASE_URL").unwrap())
        .await
        .unwrap();
    let restart = PgSearch::new(reopened.clone());
    assert!(restart.indexnow_acquire_sender().await.unwrap().is_none());
    let state = restart.indexnow_diagnostics().await.unwrap();
    assert!((3590..=3600).contains(&state.sender_pause_seconds));
    assert_eq!(state.last_outcome.as_deref(), Some("uncertain"));
    assert_eq!(state.pending_capped, 1);
    assert!(!restart
        .indexnow_release_sender(epoch, 30, Some(IndexNowResponse::Accepted))
        .await
        .unwrap());
    assert!(restart.indexnow_acquire_sender().await.unwrap().is_none());

    let lost = MockProvider {
        response: IndexNowResponse::RetryAfter {
            seconds: 60,
            status: None,
        },
        calls: Default::default(),
    };
    for (i, delay) in [21_600, 86_400, 86_400].into_iter().enumerate() {
        due(pool, path).await;
        assert!(dispatch_one(&restart, &lost, scope).await.is_err());
        assert_eq!(lost.calls.lock().unwrap().len(), i + 1);
        assert!(search.indexnow_acquire_sender().await.unwrap().is_none());
        due(pool, path).await;
        assert!(search.indexnow_acquire_sender().await.unwrap().is_none());
        let state = search.indexnow_diagnostics().await.unwrap();
        assert!((delay - 10..=delay).contains(&state.sender_pause_seconds));
        assert!(restart.indexnow_acquire_sender().await.unwrap().is_none());
    }

    for delay in [60, 300, 900, 1800, 3600, 3600] {
        due(pool, path).await;
        let result = dispatch_one(&restart, &NotReady, scope).await.unwrap();
        assert_eq!(result.submitted, 0);
        assert_eq!(result.response, Some(IndexNowResponse::KeyUnavailable));
        let state = search.indexnow_diagnostics().await.unwrap();
        assert!((delay - 10..=delay).contains(&state.sender_pause_seconds));
    }

    // An ordinary accepted probe restores normal throughput and resets both
    // backoff streaks. No recovery procedure or queue deletion is involved.
    due(pool, path).await;
    let accepted = MockProvider {
        response: IndexNowResponse::Accepted,
        calls: Default::default(),
    };
    let report = dispatch_one(&restart, &accepted, scope).await.unwrap();
    assert_eq!((report.submitted, report.settled), (1, 1));
    let state: (i32, i32, bool, bool) = sqlx::query_as(
        "SELECT preflight_streak,uncertain_streak,dispatch_pending,failure_since IS NULL
         FROM seo_indexnow_sender WHERE singleton",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(state, (0, 0, false, true));
    reopened.close().await;
}

async fn check_batched_dispatch(pool: &PgPool, search: &PgSearch) {
    let label: String = sqlx::query_scalar("SELECT 'seo-batch-'||gen_random_uuid()::text")
        .fetch_one(pool)
        .await
        .unwrap();
    let books: Vec<i64> = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level,tags)
         SELECT 'ci:indexnow:batch:'||gen_random_uuid()::text,'ru',
                'Batch fixture','public','basic',ARRAY[$1::text]
         FROM generate_series(1,30) RETURNING id",
    )
    .bind(&label)
    .fetch_all(pool)
    .await
    .unwrap();
    let chapters: Vec<i64> = sqlx::query_scalar(
        "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
         SELECT id,1,'Batch chapter','public','free',0
         FROM unnest($1::bigint[]) AS ids(id) RETURNING id",
    )
    .bind(&books)
    .fetch_all(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
         SELECT id,1,'Batch fixture text' FROM unnest($1::bigint[]) AS ids(id)",
    )
    .bind(&chapters)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO chapter_publications(chapter_id,version_id)
         SELECT chapter_id,id FROM chapter_versions WHERE chapter_id=ANY($1)",
    )
    .bind(&chapters)
    .execute(pool)
    .await
    .unwrap();

    let generation: i64 = sqlx::query_scalar(
        "SELECT COALESCE((SELECT active_generation FROM seo_chapter_rollout WHERE singleton),1)",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let chapter: i64 = sqlx::query_scalar("SELECT id FROM chapters WHERE book_id=$1")
        .bind(books[29])
        .fetch_one(pool)
        .await
        .unwrap();
    let identity = search
        .seo_delivery_identity(u64::try_from(chapter).unwrap())
        .await
        .unwrap()
        .unwrap();
    let hash: Vec<u8> =
        sqlx::query_scalar("SELECT sha256(convert_to('Batch fixture text','UTF8'))")
            .fetch_one(pool)
            .await
            .unwrap();
    assert!(search
        .record_seo_delivery_evidence(
            generation,
            SeoDeliveryEvidence {
                identity,
                body_sha256: hash.try_into().unwrap(),
                body_bytes: 18,
            },
        )
        .await
        .unwrap());

    let scope = IndexNowScope::new(true, Some(generation), true).unwrap();
    let books_only = IndexNowScope::new(true, None, false).unwrap();
    let mut paths: Vec<_> = books
        .iter()
        .map(|id| IndexNowPath::parse(&format!("/books/{id}")).unwrap())
        .collect();
    let chapter_path = IndexNowPath::parse(&format!("/reader/{chapter}")).unwrap();
    let topic = CatalogTopic::new(CatalogTopicKind::Tag, &label).unwrap();
    paths.push(chapter_path.clone());
    paths.push(IndexNowPath::parse(&topic.path()).unwrap());
    for path in &paths {
        assert!(search
            .indexnow_observe_public(path, generation, [1; 32], None, true)
            .await
            .unwrap());
    }
    elapsed(pool).await;
    let epoch = search.indexnow_acquire_sender().await.unwrap().unwrap();
    let claims = search.indexnow_claim(scope, epoch, 32).await.unwrap();
    assert_eq!(claims.len(), 32);
    assert_eq!(
        search
            .indexnow_claims_current(&claims, scope, epoch)
            .await
            .unwrap(),
        vec![true; 32]
    );
    let books_expected: Vec<_> = claims
        .iter()
        .map(|claim| books_only.allows(&claim.path))
        .collect();
    assert_eq!(
        search
            .indexnow_claims_current(&claims, books_only, epoch)
            .await
            .unwrap(),
        books_expected
    );
    assert_eq!(
        search
            .indexnow_claims_current(&claims, scope, epoch + 1)
            .await
            .unwrap(),
        vec![false; 32]
    );
    let duplicate = [claims[0].clone(), claims[0].clone()];
    assert_eq!(
        search
            .indexnow_claims_current(&duplicate, scope, epoch)
            .await,
        Err(SearchError::Invalid)
    );
    assert_eq!(
        search.indexnow_finish_batch(&duplicate, None).await,
        Err(SearchError::Invalid)
    );
    assert_eq!(search.indexnow_finish_batch(&[], None).await.unwrap(), 0);

    // Simulate two changes after the checked batch was sent. The global
    // response must be recorded before settling the exact URL revisions.
    assert!(search
        .indexnow_observe_public(&paths[0], generation, [2; 32], None, true)
        .await
        .unwrap());
    sqlx::query("UPDATE seo_indexnow_urls SET lease_until=now() WHERE path=$1")
        .bind(paths[1].as_str())
        .execute(pool)
        .await
        .unwrap();
    assert!(search.indexnow_begin_submission(epoch).await.unwrap());
    assert!(search
        .indexnow_release_sender(epoch, 30, Some(IndexNowResponse::Accepted))
        .await
        .unwrap());
    assert_eq!(
        search.indexnow_finish_batch(&claims, None).await.unwrap(),
        30
    );
    assert_eq!(
        search.indexnow_finish_batch(&claims, None).await.unwrap(),
        0
    );
    elapsed(pool).await;
    let provider = MockProvider {
        response: IndexNowResponse::Accepted,
        calls: Default::default(),
    };
    let report = dispatch_one(search, &provider, scope).await.unwrap();
    assert_eq!(
        (
            report.claimed,
            report.submitted,
            report.settled,
            report.stale
        ),
        (2, 2, 2, 0)
    );

    // A held book with an unrefreshed public fingerprint must not be sent.
    // The withdrawn chapter is a separate live (not verified) gate shape.
    assert!(search
        .indexnow_observe_public(&paths[0], generation, [3; 32], None, true)
        .await
        .unwrap());
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(books[0])
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE chapters SET admin_hold=true WHERE id=$1")
        .bind(chapter)
        .execute(pool)
        .await
        .unwrap();
    assert!(search
        .indexnow_withdraw(&chapter_path, generation)
        .await
        .unwrap());
    elapsed(pool).await;
    let provider = MockProvider {
        response: IndexNowResponse::Accepted,
        calls: Default::default(),
    };
    let report = dispatch_one(search, &provider, scope).await.unwrap();
    assert_eq!(
        (
            report.claimed,
            report.deferred,
            report.submitted,
            report.settled,
            report.stale
        ),
        (2, 1, 1, 1, 0)
    );
    assert_eq!(
        provider.calls.lock().unwrap().as_slice(),
        &[vec![chapter_path]]
    );
    let deferred: bool = sqlx::query_scalar(
        "SELECT pending AND lease_until IS NULL AND next_attempt_at>now()
         FROM seo_indexnow_urls WHERE path=$1",
    )
    .bind(paths[0].as_str())
    .fetch_one(pool)
    .await
    .unwrap();
    assert!(deferred);
    let path_names: Vec<_> = paths.iter().map(IndexNowPath::as_str).collect();
    sqlx::query("DELETE FROM seo_indexnow_urls WHERE path=ANY($1)")
        .bind(&path_names)
        .execute(pool)
        .await
        .unwrap();
    for statement in [
        "DELETE FROM seo_chapter_delivery_evidence WHERE chapter_id=ANY($1)",
        "DELETE FROM chapter_publications WHERE chapter_id=ANY($1)",
        "DELETE FROM chapter_versions WHERE chapter_id=ANY($1)",
        "DELETE FROM chapters WHERE id=ANY($1)",
    ] {
        sqlx::query(statement)
            .bind(&chapters)
            .execute(pool)
            .await
            .unwrap();
    }
    sqlx::query("DELETE FROM books WHERE id=ANY($1)")
        .bind(&books)
        .execute(pool)
        .await
        .unwrap();
}
