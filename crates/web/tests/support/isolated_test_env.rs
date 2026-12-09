//! Run one integration test with process-local flags set before libtest/Tokio starts.
use std::process::Command;

const CHILD_TEST: &str = "TOR_ISOLATED_TEST_CHILD";

/// True in the parent after the exact child test has passed; false in the child.
pub(super) fn ran_in_child(test_name: &str, flags: &[&str]) -> bool {
    let settings: Vec<_> = flags.iter().map(|&name| (name, Some("1"))).collect();
    ran_in_child_with_env(test_name, &settings)
}

pub(super) fn is_child(test_name: &str) -> bool {
    std::env::var(CHILD_TEST).ok().as_deref() == Some(test_name)
}

/// A missing value must be absent in the child, not an empty string.
pub(super) fn ran_in_child_with_env(test_name: &str, settings: &[(&str, Option<&str>)]) -> bool {
    if is_child(test_name) {
        for &(name, value) in settings {
            assert_eq!(
                std::env::var_os(name).as_deref(),
                value.map(std::ffi::OsStr::new),
                "{name}"
            );
        }
        return false;
    }

    run_in_child_with_env(test_name, settings);
    true
}

/// Run an additional isolated phase, even when the caller is itself a child.
pub(super) fn run_in_child_with_env(test_name: &str, settings: &[(&str, Option<&str>)]) {
    let mut command = Command::new(std::env::current_exe().expect("test executable"));
    command
        .arg(test_name)
        .args([
            "--exact",
            "--include-ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_TEST, test_name);
    for &(name, value) in settings {
        match value {
            Some(value) => {
                command.env(name, value);
            }
            None => {
                command.env_remove(name);
            }
        }
    }
    let output = command.output().expect("isolated test process");
    let stdout = String::from_utf8_lossy(&output.stdout);
    print!("{stdout}");
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    assert!(
        output.status.success() && stdout.contains("test result: ok. 1 passed;"),
        "expected exactly one successful child test: {test_name}"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_name(name: &str) -> String {
        let (_, module) = module_path!().split_once("::").expect("test module");
        format!("{module}::{name}")
    }

    #[test]
    fn child_environment_can_remove_and_set_values() {
        const FLAG: &str = "TOR_ISOLATED_TEST_VALUE";
        let before = std::env::var_os(FLAG);
        let path_before = std::env::var_os("PATH");
        let settings = [(FLAG, Some("0")), ("PATH", None)];
        if ran_in_child_with_env(
            &test_name("child_environment_can_remove_and_set_values"),
            &settings,
        ) {
            assert_eq!(std::env::var_os(FLAG), before);
            assert_eq!(std::env::var_os("PATH"), path_before);
        } else {
            assert_eq!(before.as_deref(), Some(std::ffi::OsStr::new("0")));
            assert!(path_before.is_none());
        }
    }

    #[test]
    fn nested_child_phases_do_not_leak_settings() {
        const FLAG: &str = "TOR_ISOLATED_TEST_NESTED_PHASE";
        let test = test_name("nested_child_phases_do_not_leak_settings");
        let before = std::env::var_os(FLAG);
        if !is_child(&test) {
            run_in_child_with_env(&test, &[(FLAG, Some("outer"))]);
            assert_eq!(std::env::var_os(FLAG), before);
            return;
        }
        match std::env::var(FLAG).as_deref() {
            Ok("outer") => {
                run_in_child_with_env(&test, &[(FLAG, Some("inner"))]);
                run_in_child_with_env(&test, &[(FLAG, None)]);
                assert_eq!(std::env::var(FLAG).as_deref(), Ok("outer"));
            }
            Ok("inner") => assert!(is_child(&test)),
            Err(std::env::VarError::NotPresent) => assert!(is_child(&test)),
            _ => panic!("unexpected fixture phase"),
        }
    }

    #[test]
    fn child_environment_isolated() {
        const FLAG: &str = "TOR_ISOLATED_TEST_PROBE";
        let before = std::env::var_os(FLAG);
        if ran_in_child(&test_name("child_environment_isolated"), &[FLAG]) {
            assert_eq!(std::env::var_os(FLAG), before);
        } else {
            assert_eq!(before.as_deref(), Some(std::ffi::OsStr::new("1")));
        }
    }
}
