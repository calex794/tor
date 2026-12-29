//! Test-only PostgreSQL fixtures; tor-web deliberately has no SQLx dependency.
use std::process::Command;

pub(super) fn sql(database: &str, statement: &str) -> String {
    let url = reqwest::Url::parse(database).expect("isolated PostgreSQL URL");
    assert!(
        matches!(url.scheme(), "postgres" | "postgresql")
            && url.host_str() == Some("127.0.0.1")
            && url.port().unwrap_or(5432) == 5432
            && url.username() == "tor_app"
            && url.path() == "/tor_ci"
            && url.query().is_none()
            && url.fragment().is_none(),
        "book creation fixture requires isolated loopback tor_ci"
    );
    let result = Command::new("psql")
        .args([
            "-X",
            "-A",
            "-t",
            "-q",
            "-v",
            "ON_ERROR_STOP=1",
            "--dbname",
            database,
            "--command",
            statement,
        ])
        .output()
        .expect("psql installed");
    assert!(
        result.status.success(),
        "isolated book creation fixture SQL failed"
    );
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
}
