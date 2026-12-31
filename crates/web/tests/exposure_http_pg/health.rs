//! Actual managed worker, HTTP fences and disabled historical reads.
use super::*;
#[path = "health/expiry.rs"]
mod expiry;

async fn accounts(f: &Fixture) -> PgAccounts {
    let catalog = PgCatalog::connect(&f.url).await.unwrap();
    let pool = catalog.pool();
    PgAccounts::from_pool(pool)
}
fn latest(f: &Fixture) -> i64 {
    sql(&f.url, "SELECT max(epoch) FROM flow_observation_epochs")
        .parse()
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires disposable PostgreSQL18 tor_ci"]
async fn managed_stop_drains_queued_cards_before_retiring_the_epoch() {
    let f = Fixture::new().await;
    // Fixture::new already starts an unmanaged observation worker sharing the
    // singleton PG state row. Its tick/prune can contend with the second worker
    // under test, even though this is the no-contention 64/64 drain scenario.
    // Stop that fixture-only worker before testing the managed collector.
    f.worker.abort();
    tokio::time::timeout(Duration::from_secs(2), async {
        while !f.worker.is_finished() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the fixture-only worker must stop before the managed drain");
    expiry::seed(&f);
    let accounts = accounts(&f).await;
    let (runtime, mut worker) = Runtime::new(accounts.clone(), ORIGIN.into(), false, None);
    worker.prepare().await.unwrap();
    let epoch = latest(&f);
    let issuer = runtime.issuer();
    let collector = worker.spawn_managed();
    let probe = collector.probe();
    expiry::assert_caught_up(&f).await;
    for _ in 0..64 {
        assert!(issuer.issue(f.card()).is_some());
    }
    // These producers have returned; this fixture has no in-flight HTTP request.
    assert!(collector.shutdown_after_http_drained().await);
    assert!(!probe.snapshot().ready);
    assert_eq!(probe.snapshot().queued, 64);
    assert_eq!(probe.snapshot().persisted, 64);
    assert_eq!(
        probe.snapshot().failed,
        0,
        "the isolated drain must not silently mark any proof as failed"
    );
    assert_eq!(
        sql(
            &f.url,
            &format!("SELECT retired FROM flow_observation_epochs WHERE epoch={epoch}")
        ),
        "t"
    );
    f.cleanup().await;
}

// #1079: a drained queue can have failed writes. Durable retirement is not
// evidence that every issued proof was persisted. The affected UTC period must
// remain explicitly unmeasurable, and the counters must not claim 64/64.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires disposable PostgreSQL18 tor_ci"]
async fn managed_stop_with_bounded_pg_loss_retires_but_marks_degraded_measurement() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Child, ChildStdin, Stdio};

    struct HeldStateRow(Child, Option<ChildStdin>);
    impl Drop for HeldStateRow {
        fn drop(&mut self) {
            if let Some(mut input) = self.1.take() {
                let _ = writeln!(input, "ROLLBACK;\n\\q");
                let _ = input.flush();
            }
            let _ = self.0.wait();
        }
    }

    let f = Fixture::new().await;
    let accounts = accounts(&f).await;
    let (runtime, mut worker) = Runtime::new(accounts, ORIGIN.into(), false, None);
    worker.prepare().await.unwrap();
    let epoch = latest(&f);
    let collector = worker.spawn_managed();
    let probe = collector.probe();
    let issuer = runtime.issuer();

    // Allow the worker's initial housekeeping tick to finish before forcing
    // the exact row-lock conflict during the 64 queued proof registrations.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut child = Command::new("psql")
        .args(["-XAtq", "-v", "ON_ERROR_STOP=1", "--dbname", &f.url])
        .env(
            "PGOPTIONS",
            "-c statement_timeout=5000 -c idle_in_transaction_session_timeout=10000",
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    writeln!(
        input,
        "BEGIN; SELECT 'LOCKED' FROM flow_observation_state WHERE singleton FOR UPDATE;"
    )
    .unwrap();
    input.flush().unwrap();
    let mut line = String::new();
    assert!(
        output.read_line(&mut line).unwrap() > 0 && line.trim() == "LOCKED",
        "the disposable PostgreSQL row-lock holder did not start"
    );
    let blocker = HeldStateRow(child, Some(input));

    for _ in 0..64 {
        assert!(issuer.issue(f.card()).is_some());
    }
    assert!(
        collector.shutdown_after_http_drained().await,
        "a durably loss-marked retirement is still a complete HTTP stop witness"
    );
    let snapshot = probe.snapshot();
    assert!(!snapshot.ready);
    assert_eq!(snapshot.queued, 64);
    assert_eq!(
        snapshot.persisted, 0,
        "failed proofs must not count as stored"
    );
    assert!(
        snapshot.failed >= 64,
        "each failed registration must increment the error counter"
    );
    assert_eq!(
        sql(
            &f.url,
            &format!("SELECT retired FROM flow_observation_epochs WHERE epoch={epoch}")
        ),
        "t",
        "the managed collector must retire only after the queue settled"
    );
    assert_eq!(
        sql(
            &f.url,
            &format!(
                "SELECT coalesce(bool_or(failed),false) FROM flow_observation_health_hourly WHERE epoch={epoch}"
            )
        ),
        "t",
        "retirement must durably record the affected window as failed"
    );

    drop(blocker);
    f.cleanup().await;
}

// #1079: intentionally split one 64-proof wave into a committed prefix and
// a blocked suffix. This reproduces the observed 7/64 *accounting*, not the
// unknown identity of the original external/fixture lock holder.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires disposable PostgreSQL18 tor_ci"]
async fn seven_of_sixty_four_proofs_mark_bounded_lock_loss_not_success() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Child, ChildStdin, Stdio};

    struct HeldStateRow(Child, Option<ChildStdin>);
    impl Drop for HeldStateRow {
        fn drop(&mut self) {
            if let Some(mut input) = self.1.take() {
                let _ = writeln!(input, "ROLLBACK;\n\\q");
                let _ = input.flush();
            }
            let _ = self.0.wait();
        }
    }

    let f = Fixture::new().await;
    // A separate fixture worker would introduce an uncontrolled second locker.
    // Only the deliberately held PostgreSQL transaction may block this test.
    f.worker.abort();
    tokio::time::timeout(Duration::from_secs(2), async {
        while !f.worker.is_finished() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("fixture worker did not exit");

    let accounts = accounts(&f).await;
    let (runtime, mut worker) = Runtime::new(accounts, ORIGIN.into(), false, None);
    worker.prepare().await.unwrap();
    let epoch = latest(&f);
    let collector = worker.spawn_managed();
    let probe = collector.probe();
    let issuer = runtime.issuer();

    // Let the worker finish its initial housekeeping before testing the batch.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(probe.snapshot().failed, 0);
    for _ in 0..7 {
        assert!(issuer.issue(f.card()).is_some());
    }
    for _ in 0..100 {
        if probe.snapshot().persisted == 7 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(probe.snapshot().persisted, 7, "the first seven must commit");
    assert_eq!(probe.snapshot().failed, 0);

    let mut child = Command::new("psql")
        .args(["-XAtq", "-v", "ON_ERROR_STOP=1", "--dbname", &f.url])
        .env(
            "PGOPTIONS",
            "-c statement_timeout=5000 -c idle_in_transaction_session_timeout=10000",
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    writeln!(
        input,
        "BEGIN; SELECT 'LOCKED' FROM flow_observation_state WHERE singleton FOR UPDATE;"
    )
    .unwrap();
    input.flush().unwrap();
    let mut line = String::new();
    assert!(
        output.read_line(&mut line).unwrap() > 0 && line.trim() == "LOCKED",
        "controlled row-lock holder did not start"
    );
    let blocker = HeldStateRow(child, Some(input));

    // Lock is definitely held before any of the remaining 57 registrations.
    for _ in 0..57 {
        assert!(issuer.issue(f.card()).is_some());
    }
    assert!(
        collector.shutdown_after_http_drained().await,
        "settled-but-failed work still needs a durable retirement witness"
    );
    let snapshot = probe.snapshot();
    assert!(!snapshot.ready);
    assert_eq!(snapshot.queued, 64);
    assert_eq!(
        snapshot.persisted, 7,
        "57 rejected proofs must never be counted"
    );
    assert!(
        snapshot.failed >= 57,
        "each rejected registration must be marked failed"
    );
    assert_eq!(
        sql(
            &f.url,
            &format!(
                "SELECT coalesce(sum(opportunities),0) FROM flow_observation_hourly WHERE book_id={}",
                f.book
            )
        ),
        "7",
        "the durable hourly aggregate must contain only committed proofs"
    );
    assert_eq!(
        sql(
            &f.url,
            &format!("SELECT retired FROM flow_observation_epochs WHERE epoch={epoch}")
        ),
        "t",
        "retirement must be durable after all queue entries settled"
    );
    assert_eq!(
        sql(
            &f.url,
            &format!(
                "SELECT coalesce(bool_or(failed),false) FROM flow_observation_health_hourly WHERE epoch={epoch}"
            )
        ),
        "t",
        "7/64 cannot be reported as a complete healthy measurement"
    );

    drop(blocker);
    f.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires disposable PostgreSQL18 tor_ci"]
async fn forced_abort_disables_issuance_and_keeps_the_epoch_unresolved() {
    let f = Fixture::new().await;
    let accounts = accounts(&f).await;
    let (runtime, mut worker) = Runtime::new(accounts.clone(), ORIGIN.into(), false, None);
    worker.prepare().await.unwrap();
    let epoch = latest(&f);
    let collector = worker.spawn_managed();
    let probe = collector.probe();
    collector.abort();
    assert!(!probe.snapshot().ready);
    assert!(runtime.issuer().issue(f.card()).is_none());
    assert_eq!(
        sql(
            &f.url,
            &format!("SELECT retired FROM flow_observation_epochs WHERE epoch={epoch}")
        ),
        "f",
        "abort is not evidence of drained HTTP ingress"
    );
    f.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires disposable PostgreSQL18 tor_ci"]
async fn expired_database_epoch_returns_503_and_persists_the_known_failure_on_handoff() {
    let f = Fixture::new().await;
    let proof = f.proof().await;
    let accounts = accounts(&f).await;
    let (runtime, mut parked) = Runtime::new(accounts.clone(), ORIGIN.into(), false, None);
    parked.prepare().await.unwrap();
    let epoch = latest(&f);
    let app = runtime.clone().attach(Router::new());
    sql(
        &f.url,
        &format!(
            "UPDATE flow_observation_epochs SET lease_until_ms=confirmed_ms WHERE epoch={epoch}"
        ),
    );
    private(
        &send(
            &app,
            "POST",
            API,
            "",
            ORIGIN,
            &payload(&proof, "rendered").to_string(),
        )
        .await,
        StatusCode::SERVICE_UNAVAILABLE,
    );
    assert!(!runtime.queue_snapshot().ready);
    assert_eq!(runtime.queue_snapshot().failed, 1);
    assert!(runtime.issuer().issue(f.card()).is_none());
    assert_eq!(
        parked.prepare().await,
        Err(tor_recommendations::domain::exposure::ExposureError::Expired)
    );
    parked.prepare().await.unwrap();
    let next = latest(&f);
    assert_ne!(next, epoch);
    assert_eq!(sql(&f.url, &format!("SELECT coalesce(bool_or(failed),false) FROM flow_observation_health_hourly WHERE epoch={next}")), "t");
    // A dropped worker is deliberately unresolved; no false graceful witness.
    drop(parked);
    assert!(!runtime.queue_snapshot().ready);
    f.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires disposable PostgreSQL18 tor_ci"]
async fn unavailable_collector_keeps_admin_history_and_rejects_callbacks() {
    let f = Fixture::new().await;
    let proof = f.proof().await;
    let accounts = accounts(&f).await;
    sql(
        &f.url,
        &format!(
            "INSERT INTO account_roles(user_id,role) VALUES({},'administrator')",
            f.actor
        ),
    );
    let (runtime, parked) = Runtime::new(accounts, ORIGIN.into(), false, None);
    let app = runtime.attach_routes(Router::new());
    private(
        &send(
            &app,
            "POST",
            API,
            "",
            ORIGIN,
            &payload(&proof, "rendered").to_string(),
        )
        .await,
        StatusCode::SERVICE_UNAVAILABLE,
    );
    private(
        &send(&app, "GET", REPORT, &f.cookie, "", "").await,
        StatusCode::OK,
    );
    drop(parked);
    f.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires disposable PostgreSQL18 tor_ci"]
async fn managed_queue_eof_waits_for_http_drained_witness() {
    let f = Fixture::new().await;
    let accounts = accounts(&f).await;
    let (runtime, mut worker) = Runtime::new(accounts, ORIGIN.into(), false, None);
    worker.prepare().await.unwrap();
    let epoch = latest(&f);
    let issuer = runtime.issuer();
    let app = runtime.clone().attach(Router::new());
    let collector = worker.spawn_managed();
    let probe = collector.probe();
    assert!(issuer.issue(f.card()).is_some());
    // The actual server drops its Router before sending the collector witness.
    // Drop every sender for this worker, including the retained Runtime clone.
    drop(issuer);
    drop(runtime);
    drop(app);
    tokio::time::timeout(Duration::from_secs(3), async {
        while probe.snapshot().ready {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("worker did not observe queue EOF");
    assert_eq!(probe.snapshot().queued, 1);
    assert_eq!(probe.snapshot().persisted, 1);
    assert_eq!(
        sql(
            &f.url,
            &format!("SELECT retired FROM flow_observation_epochs WHERE epoch={epoch}")
        ),
        "f",
        "queue EOF is not proof that the HTTP owner supplied its stop witness"
    );
    assert!(
        collector.shutdown_after_http_drained().await,
        "managed worker must remain available to consume the later witness"
    );
    assert!(!probe.snapshot().ready);
    assert_eq!(
        sql(
            &f.url,
            &format!("SELECT retired FROM flow_observation_epochs WHERE epoch={epoch}")
        ),
        "t"
    );
    f.cleanup().await;
}

// #1134: a real hourly row lock must reject its own callback with 503 and
// leave no durable view, without globally disabling the already healthy worker.
// After release the same epoch must accept 204 without waiting for a checkpoint.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires disposable PostgreSQL18 tor_ci"]
async fn hourly_aggregate_lock_fails_closed_then_same_collector_recovers_exactly_once() {
    let f = Fixture::new().await;
    let proof = f.proof().await;
    let epoch = latest(&f);
    let rendered = payload(&proof, "rendered").to_string();
    let viewed = payload(&proof, "view").to_string();

    // The original log reported a tuple lock timeout. Use a separate psql
    // transaction, exactly as the existing authority-lock test does, without
    // changing shared Cargo dependencies or the production connection pool.
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Child, ChildStdin, Stdio};
    struct HeldHourlyRow(Child, Option<ChildStdin>);
    impl Drop for HeldHourlyRow {
        fn drop(&mut self) {
            if let Some(mut stdin) = self.1.take() {
                let _ = writeln!(stdin, "ROLLBACK;\n\\q");
                let _ = stdin.flush();
            }
            let _ = self.0.wait();
        }
    }
    let mut child = Command::new("psql")
        .args(["-XAtq", "-v", "ON_ERROR_STOP=1", "--dbname", &f.url])
        .env(
            "PGOPTIONS",
            "-c statement_timeout=5000 -c idle_in_transaction_session_timeout=10000",
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    writeln!(
        input,
        "BEGIN; SELECT opportunities FROM flow_observation_hourly WHERE book_id={} FOR UPDATE; SELECT 'LOCKED';",
        f.book
    )
    .unwrap();
    input.flush().unwrap();
    let mut locked = false;
    for _ in 0..4 {
        let mut line = String::new();
        assert!(
            output.read_line(&mut line).unwrap() > 0,
            "row-lock holder exited"
        );
        if line.trim() == "LOCKED" {
            locked = true;
            break;
        }
        assert_eq!(
            line.trim(),
            "1",
            "expected exactly one persisted opportunity"
        );
    }
    assert!(locked, "the exact aggregate row lock was not acquired");
    let blocker = HeldHourlyRow(child, Some(input));

    let rejected = tokio::time::timeout(
        Duration::from_secs(2),
        f.send("POST", API, "", ORIGIN, &rendered),
    )
    .await
    .expect("a blocked hourly aggregate must not hang the HTTP reader pool");
    private(&rejected, StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        f.runtime.queue_snapshot().ready,
        "a rejected hourly write must not retire a healthy epoch"
    );
    // The first 1s after proof issuance is intentionally 425 Too Early; wait
    // until the view becomes eligible before proving a *real* row-lock 503.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    private(
        &f.send("POST", API, "", ORIGIN, &viewed).await,
        StatusCode::SERVICE_UNAVAILABLE,
    );

    drop(blocker);
    // SQL writes in the aborted HTTP transaction must all roll back, including
    // proof event flags. The original persisted opportunity remains untouched.
    assert_eq!(
        sql(
            &f.url,
            &format!(
                "SELECT opportunities||','||rendered||','||views||','||clicks||','||replayed FROM flow_observation_hourly WHERE book_id={}",
                f.book
            )
        ),
        "1,0,0,0,0",
        "failed callbacks must not invent a rendered card or view"
    );
    tokio::time::timeout(Duration::from_secs(1), f.store.describe(&proof))
        .await
        .expect("the reader pool must remain usable after the lock")
        .expect("the original proof must remain valid");

    // The original healthy lease must remain usable without restarting the
    // collector or waiting for a separate 5-second health tick.
    assert!(
        f.runtime.queue_snapshot().ready,
        "a row-local lock timeout must not disable the entire collector"
    );
    assert_eq!(
        latest(&f),
        epoch,
        "the short SQL lock must recover within the existing collector epoch"
    );

    private(
        &f.send("POST", API, "", ORIGIN, &rendered).await,
        StatusCode::NO_CONTENT,
    );
    tokio::time::sleep(Duration::from_millis(1100)).await;
    private(
        &f.send("POST", API, "", ORIGIN, &viewed).await,
        StatusCode::NO_CONTENT,
    );
    private(
        &f.send("POST", API, "", ORIGIN, &viewed).await,
        StatusCode::NO_CONTENT,
    );
    private(
        &f.send("POST", API, "", "https://evil.invalid", &viewed)
            .await,
        StatusCode::FORBIDDEN,
    );
    assert_eq!(
        sql(
            &f.url,
            &format!(
                "SELECT opportunities||','||rendered||','||views||','||clicks||','||replayed FROM flow_observation_hourly WHERE book_id={}",
                f.book
            )
        ),
        "1,1,1,0,1",
        "a recovered callback and replay must count only one durable view"
    );
    assert_eq!(
        sql(
            &f.url,
            &format!(
                "SELECT count(*) FROM rec_subjects WHERE user_id={}",
                f.actor
            )
        ),
        "0",
        "anonymous observation must not create a reader identity"
    );
    f.cleanup().await;
}

// A checkpoint lock timeout is different from an hourly callback lock:
// the legacy worker must close issuance and callbacks until PostgreSQL
// proves the epoch live again. Recovery must not wait the full 5s tick.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires disposable PostgreSQL18 tor_ci"]
async fn legacy_checkpoint_lock_recovers_before_next_tick_and_records_failure() {
    let f = Fixture::new().await;
    let proof = f.proof().await;
    let epoch = latest(&f);
    let rendered = payload(&proof, "rendered").to_string();
    let viewed = payload(&proof, "view").to_string();
    private(
        &f.send("POST", API, "", ORIGIN, &rendered).await,
        StatusCode::NO_CONTENT,
    );
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let failed_before = f.runtime.queue_snapshot().failed;
    let lock = hold_table(&f.url, "flow_observation_epochs");
    tokio::time::timeout(Duration::from_secs(7), async {
        loop {
            let snapshot = f.runtime.queue_snapshot();
            if !snapshot.ready && snapshot.failed > failed_before {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the real checkpoint lock must close the legacy gate");
    assert!(f.runtime.issuer().issue(f.card()).is_none());
    private(
        &f.send("POST", API, "", ORIGIN, &viewed).await,
        StatusCode::SERVICE_UNAVAILABLE,
    );
    let failed = f.runtime.queue_snapshot().failed;
    drop(lock);

    let counter_sql = format!(
        "SELECT failed_seen >= {failed} FROM flow_observation_epochs WHERE epoch={epoch}"
    );
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if f.runtime.queue_snapshot().ready && sql(&f.url, &counter_sql) == "t" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("legacy checkpoint must recover and persist failures before the normal tick");
    assert_eq!(latest(&f), epoch);
    private(
        &f.send("POST", API, "", ORIGIN, &viewed).await,
        StatusCode::NO_CONTENT,
    );
    private(
        &f.send("POST", API, "", ORIGIN, &viewed).await,
        StatusCode::NO_CONTENT,
    );
    let totals_sql = format!(
        "SELECT opportunities||','||rendered||','||views||','||replayed FROM flow_observation_hourly WHERE book_id={}",
        f.book
    );
    assert_eq!(sql(&f.url, &totals_sql), "1,1,1,1");
    let health_sql = format!(
        "SELECT coalesce(bool_or(failed),false) FROM flow_observation_health_hourly WHERE epoch={epoch}"
    );
    assert_eq!(sql(&f.url, &health_sql), "t");
    f.cleanup().await;
}
