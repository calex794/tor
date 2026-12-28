// Keep the independent Python oracle until both compatibility modes are retired.
#[test]
#[cfg(target_os = "linux")]
fn compare_all_legacy_fields_against_python() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/compare_security_reports.py");
    let status = std::process::Command::new("python3")
        .arg("-B")
        .arg(path)
        .arg(env!("CARGO_BIN_EXE_tor-security"))
        .status()
        .unwrap();
    assert!(status.success());
}
