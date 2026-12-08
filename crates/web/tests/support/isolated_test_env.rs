//! Run one integration test with process-local flags set before libtest/Tokio starts.
use std::process::Command;

const CHILD_TEST: &str = "TOR_ISOLATED_TEST_CHILD";

/// True in the parent after the exact child test has passed; false in the child.
pub(super) fn ran_in_child(test_name: &str, flags: &[&str]) -> bool {
    if std::env::var(CHILD_TEST).ok().as_deref() == Some(test_name) {
        for &name in flags {
            assert_eq!(std::env::var(name).ok().as_deref(), Some("1"), "{name}");
        }
        return false;
    }

    let output = Command::new(std::env::current_exe().expect("test executable"))
        .arg(test_name)
        .args([
            "--exact",
            "--include-ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_TEST, test_name)
        .envs(flags.iter().map(|&name| (name, "1")))
        .output()
        .expect("isolated test process");
    let stdout = String::from_utf8_lossy(&output.stdout);
    print!("{stdout}");
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    assert!(
        output.status.success() && stdout.contains("test result: ok. 1 passed;"),
        "expected exactly one successful child test: {test_name}"
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_environment_isolated() {
        const FLAG: &str = "TOR_ISOLATED_TEST_PROBE";
        let before = std::env::var_os(FLAG);
        if ran_in_child("isolated_env::tests::child_environment_isolated", &[FLAG]) {
            assert_eq!(std::env::var_os(FLAG), before);
        } else {
            assert_eq!(before.as_deref(), Some(std::ffi::OsStr::new("1")));
        }
    }
}
