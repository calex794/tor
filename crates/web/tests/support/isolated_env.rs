//! Run an ignored integration scenario with an immutable child-process environment.
//! No mutation of the test harness or Tokio runtime environment.
use std::{env, process::Command};

const CHILD: &str = "TOR_TEST_ISOLATED_SCENARIO";
const MARKER: &str = "TOR_TEST_ISOLATED_CHILD";

pub(super) fn assert_enabled(flags: &[&str]) {
    for name in flags {
        assert_eq!(env::var(name).as_deref(), Ok("1"), "fixture flag: {name}");
    }
}

// libtest omits the crate name, but includes enclosing modules when a
// scenario file is also mounted in another integration-test executable.
fn qualified_test_name(test_name: &str) -> String {
    let scope = module_path!()
        .strip_suffix("::isolated_env")
        .expect("fixture helper module");
    match scope.split_once("::") {
        Some((_, prefix)) => format!("{prefix}::{test_name}"),
        None => test_name.to_owned(),
    }
}

/// The private child entry point is not a standalone database scenario.
pub(super) fn selected_child(test_name: &str) -> bool {
    let test_name = qualified_test_name(test_name);
    if env::var(CHILD).ok().as_deref() == Some(test_name.as_str()) {
        println!("{MARKER} {test_name}");
        true
    } else {
        false
    }
}

/// True only in the selected child; false after a successful parent-side run.
pub(super) fn child_ready(test_name: &str, flags: &[&str]) -> bool {
    let vars: Vec<_> = flags.iter().map(|name| (*name, "1")).collect();
    configured_child_ready(test_name, &vars, &[])
}

/// An exact scenario with explicit values and absent keys, not live mutation.
pub(super) fn configured_child_ready(
    test_name: &str,
    vars: &[(&str, &str)],
    remove: &[&str],
) -> bool {
    if selected_child(test_name) {
        for (name, value) in vars {
            assert_eq!(
                env::var(name).as_deref(),
                Ok(*value),
                "fixture flag: {name}"
            );
        }
        for name in remove {
            assert_eq!(env::var_os(name), None, "absent fixture flag: {name}");
        }
        return true;
    }
    run_child(test_name, vars, remove);
    false
}

/// Exact filtering and the child marker reject a false green zero-test run.
/// Overrides/removals are applied exclusively to the new process.
pub(super) fn run_child(test_name: &str, vars: &[(&str, &str)], remove: &[&str]) {
    let test_name = qualified_test_name(test_name);
    let mut command = Command::new(env::current_exe().expect("test executable"));
    command
        .args([
            "--exact",
            test_name.as_str(),
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .envs(vars.iter().copied());
    for name in remove {
        command.env_remove(name);
    }
    let output = command
        .env(CHILD, &test_name)
        .output()
        .expect("isolated test child");
    let stdout = String::from_utf8_lossy(&output.stdout);
    print!("{stdout}");
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    assert!(
        output.status.success(),
        "isolated scenario failed: {test_name}"
    );
    assert!(
        stdout
            .lines()
            .any(|line| line.ends_with(&format!("{MARKER} {test_name}"))),
        "isolated scenario did not execute: {test_name}"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROBE: &str = "TOR_TEST_ISOLATION_PROBE";

    #[test]
    fn qualification_matches_libtest_module_path() {
        let expected = module_path!()
            .split_once("::")
            .expect("test module path")
            .1;
        assert_eq!(
            qualified_test_name("isolated_env::tests::probe_child"),
            format!("{expected}::probe_child")
        );
    }

    #[test]
    fn child_flags_do_not_change_parent_environment() {
        let before = env::var_os(PROBE);
        assert!(!child_ready("isolated_env::tests::probe_child", &[PROBE]));
        assert_eq!(env::var_os(PROBE), before);
    }

    #[test]
    #[ignore = "isolated fixture probe"]
    fn probe_child() {
        if selected_child("isolated_env::tests::probe_child") {
            assert_enabled(&[PROBE]);
        }
    }

    #[test]
    fn child_can_remove_flag_without_changing_parent() {
        let before = env::var_os(PROBE);
        run_child("isolated_env::tests::removed_probe_child", &[], &[PROBE]);
        assert_eq!(env::var_os(PROBE), before);
    }

    #[test]
    #[ignore = "isolated fixture probe"]
    fn removed_probe_child() {
        if selected_child("isolated_env::tests::removed_probe_child") {
            assert_eq!(env::var_os(PROBE), None);
        }
    }

    #[test]
    #[should_panic(expected = "isolated scenario did not execute")]
    fn wrong_filter_cannot_report_success() {
        child_ready("isolated_env::tests::missing", &[]);
    }
}
