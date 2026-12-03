//! Real PostgreSQL row contention and cancellation, isolated CI only.
use super::{pg, AdminS3Error, FreeActivationReceipt, PgAdminS3Profiles, SelectionError};
use super::{StoppedFreeS3Reconciler, APP_URL};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    time::Duration,
};

// Match the existing isolated psql row-gate pattern. On panic, killing the
// session releases its transaction; no schema or fixture data are changed.
struct ProfileGate(Child);

impl ProfileGate {
    fn hold(db: &str) -> (Self, i32) {
        assert_eq!(db, APP_URL);
        let mut gate = Self(
            Command::new("stdbuf")
                .args([
                    "-oL",
                    "psql",
                    "-XqAt",
                    "-v",
                    "ON_ERROR_STOP=1",
                    "--dbname",
                    db,
                ])
                .env("PGCONNECT_TIMEOUT", "4")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .expect("disposable PostgreSQL lock session"),
        );
        gate.0
            .stdin
            .as_mut()
            .unwrap()
            .write_all(
                b"BEGIN;\nSET LOCAL statement_timeout='5s';\n\
                  SET LOCAL idle_in_transaction_session_timeout='30s';\n\
                  SELECT pg_backend_pid();\n\
                  SELECT id FROM admin_s3_profiles WHERE id=1 FOR UPDATE;\n",
            )
            .unwrap();
        let mut out = BufReader::new(gate.0.stdout.take().unwrap());
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        let pid = line.trim().parse().expect("lock session PID");
        line.clear();
        out.read_line(&mut line).unwrap();
        assert_eq!(line.trim(), "1");
        gate.0.stdout = Some(out.into_inner());
        (gate, pid)
    }

    fn release(mut self) {
        let mut input = self.0.stdin.take().unwrap();
        input.write_all(b"ROLLBACK;\n\\q\n").unwrap();
        drop(input);
        assert!(self.0.wait().unwrap().success());
    }
}

impl Drop for ProfileGate {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

async fn wait_for_fence(db: &str, blocker: i32) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let waiting = pg(
                db,
                &format!(
                    "SELECT count(*) FROM pg_stat_activity
                     WHERE pid<>{blocker} AND {blocker}=ANY(pg_blocking_pids(pid))
                       AND state='active'
                       AND query LIKE 'SELECT id FROM admin_s3_profiles WHERE id=1 FOR SHARE%'"
                ),
            );
            if waiting == "1" {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("refresh reached real PostgreSQL row fence");
}

pub(super) async fn check_blocked_refresh(
    db: &str,
    profiles: &PgAdminS3Profiles,
    reconciler: &StoppedFreeS3Reconciler,
    receipt: &FreeActivationReceipt,
) {
    let (gate, blocker) = ProfileGate::hold(db);
    // Drop a refresh future only after PostgreSQL reports it waiting on
    // the real singleton lock. The refresh mutex must not remain held.
    tokio::select! {
        _ = reconciler.reconcile(profiles, Some(receipt)) => {
            panic!("refresh unexpectedly completed before cancellation");
        }
        () = wait_for_fence(db, blocker) => {}
    }
    // A second attempt must finish with an error within the bounded budget,
    // even while the holder remains alive. No prepared result may escape.
    let result = tokio::time::timeout(
        Duration::from_secs(12),
        reconciler.reconcile(profiles, Some(receipt)),
    )
    .await
    .expect("refresh has a bounded deadline");
    assert!(matches!(
        result,
        Err(SelectionError::Profile(AdminS3Error::Unavailable))
    ));
    gate.release();
    // The parent immediately retries concurrently and requires one shared
    // new Arc. No stale fallback or poisoned refresh mutex is acceptable.
    println!("S3_ADMIN_STOPPED_FREE_RECONCILIATION_CONTENTION_OK");
}
