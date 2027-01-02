//! Serialized real-PG recovery checks share the parent fixture and singleton.
use super::*;

pub(super) async fn check_uncertain_submission(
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
    let (left, right) = tokio::join!(
        restart.indexnow_acquire_sender(),
        search.indexnow_acquire_sender(),
    );
    assert!(left.unwrap().is_none() && right.unwrap().is_none());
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

    // A long existing restriction must survive automatic uncertainty
    // recovery even if the uncertain retry's own delay would be shorter.
    due(pool, path).await;
    assert!(dispatch_one(&restart, &lost, scope).await.is_err());
    sqlx::query(
        "UPDATE seo_indexnow_sender SET lease_until=now()-interval '1 second',
         next_attempt_at=now()+interval '48 hours',
         manual_pause_until=now()+interval '72 hours' WHERE singleton",
    )
    .execute(pool)
    .await
    .unwrap();
    assert!(restart.indexnow_acquire_sender().await.unwrap().is_none());
    assert!(
        restart
            .indexnow_diagnostics()
            .await
            .unwrap()
            .sender_pause_seconds
            >= 259_190
    );

    // Keep an actual received Retry-After in memory while its first SQL
    // receipt write waits behind another transaction. One provider call;
    // either the first write or a fenced retry persists the full deadline.
    struct LockedReceipt {
        pool: PgPool,
        calls: std::sync::atomic::AtomicUsize,
    }

    #[async_trait::async_trait]
    impl IndexNowTransport for LockedReceipt {
        async fn submit(&self, _: &[IndexNowPath]) -> Result<IndexNowResponse, SearchError> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut tx = self.pool.begin().await.unwrap();
            sqlx::query("SELECT singleton FROM seo_indexnow_sender WHERE singleton FOR UPDATE")
                .execute(&mut *tx)
                .await
                .unwrap();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
                tx.rollback().await.unwrap();
            });
            Ok(IndexNowResponse::RetryAfter {
                seconds: 172_800,
                status: Some(429),
            })
        }
    }

    due(pool, path).await;
    let locked = LockedReceipt {
        pool: pool.clone(),
        calls: std::sync::atomic::AtomicUsize::new(0),
    };
    let _report = dispatch_one(&restart, &locked, scope).await;
    assert_eq!(locked.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    let state = restart.indexnow_diagnostics().await.unwrap();
    assert_eq!(state.last_http_status, Some(429));
    assert!(state.sender_pause_seconds >= 172_790);
    assert!(restart.indexnow_acquire_sender().await.unwrap().is_none());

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
