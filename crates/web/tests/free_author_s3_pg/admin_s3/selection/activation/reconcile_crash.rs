//! A fresh OS process recovers the last durable authorization, then is killed.
//! This is an isolated test helper, not a production binary or runtime lease.
use super::{FreeActivationReceipt, PgAdminS3Profiles, StoppedFreeS3Reconciler, APP_URL, BUCKET};
use std::{
    env,
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread::{self, JoinHandle},
    time::Duration,
};
use tor_books::repositories::PgCatalog;

const CHILD_MODE: &str = "TOR_TEST_STOPPED_FREE_RECOVERY_CHILD";
const TEST_NAME: &str =
    "admin_s3::selection::activation::reconcile_crash::recover_in_child";
const READY: &str = "S3_STOPPED_CHILD_READY";

fn isolated(db: &str) {
    assert_eq!(db, APP_URL);
    assert_eq!(env::var("TEST_DATABASE_URL").as_deref(), Ok(APP_URL));
    assert_eq!(env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(
        env::var("TOR_S3_ADMIN_MASTER_KEY").as_deref(),
        Ok("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")
    );
}

fn identity(receipt: &FreeActivationReceipt) -> String {
    format!(
        "{READY} {} {} {} {} {}",
        receipt.activation_revision,
        receipt.review_revision,
        receipt.approval_id,
        receipt.bucket,
        hex::encode(receipt.generation)
    )
}

// A non-ignored helper is deliberately excluded from the parent --ignored
// CI run. It does nothing outside explicit child mode; the parent requires
// evidence from all three actual child processes before its marker.
#[tokio::test]
async fn recover_in_child() {
    if env::var(CHILD_MODE).as_deref() != Ok("1") {
        return;
    }
    let db = env::var("TEST_DATABASE_URL").unwrap();
    isolated(&db);
    let catalog = PgCatalog::connect(&db).await.unwrap();
    let profiles = PgAdminS3Profiles::new(catalog.pool().clone());
    let receipt = profiles.recorded_free_activation().await.unwrap().unwrap();
    let reconciler = StoppedFreeS3Reconciler::new(BUCKET).unwrap();
    let (observed, prepared) = reconciler
        .reconcile(&profiles, Some(&receipt))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(observed, receipt);
    assert_eq!(prepared.bucket(), receipt.bucket);
    assert_eq!(prepared.review_revision(), receipt.review_revision);
    assert_eq!(prepared.generation(), receipt.generation);
    // Only non-secret identity is written; never print SDK credentials.
    println!("{}", identity(&observed));
    std::io::stdout().flush().unwrap();
    // Remain alive holding the prepared Arc until killed. The watchdog
    // terminates even an orphaned child; normal exit is not test success.
    tokio::time::sleep(Duration::from_secs(60)).await;
    drop(prepared);
    panic!("parent did not terminate recovery child");
}

struct RecoveryChild {
    process: Child,
    reader: Option<JoinHandle<()>>,
}

impl Drop for RecoveryChild {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

pub(super) fn recover_then_kill(db: &str, expected: &FreeActivationReceipt) {
    isolated(db);
    let mut child = RecoveryChild {
        process: Command::new(env::current_exe().unwrap())
            .args(["--exact", TEST_NAME, "--nocapture", "--test-threads=1"])
            .env(CHILD_MODE, "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("fresh stopped recovery test process"),
        reader: None,
    };
    let stdout = child.process.stdout.take().unwrap();
    let (send, receive) = mpsc::channel();
    child.reader = Some(thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            // libtest may print its test name on the same line.
            if let Some((_, value)) = line.split_once(READY) {
                let _ = send.send(format!("{READY}{value}"));
                break;
            }
        }
    }));
    let observed = receive
        .recv_timeout(Duration::from_secs(20))
        .expect("child recovered the durable receipt within deadline");
    assert_eq!(observed, identity(expected));
    assert!(child.process.try_wait().unwrap().is_none());
    child.process.kill().expect("force recovery child exit");
    let status = child.process.wait().unwrap();
    assert!(!status.success());
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(status.signal(), Some(9));
    }
}
