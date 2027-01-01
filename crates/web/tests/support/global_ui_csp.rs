//! Exact CSP contract for ordinary private pages; never use this for readers
//! or administrative pages that intentionally retain script-src 'none'.
use axum::response::Response;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use sha2::{Digest, Sha256};

pub(crate) fn assert_private_shell(response: &Response) {
    let headers = response.headers();
    assert_eq!(headers.get_all("content-security-policy").iter().count(), 1);
    let policy = headers["content-security-policy"].to_str().unwrap();
    let aggregate = include_str!("../../assets/tor-appearance.js");
    let preferences = aggregate.split_once("\n// SEARCH-V2.1.").unwrap().0;
    let support = include_bytes!("../../assets/newboo-support-widget.js");
    let hash = |bytes: &[u8]| format!("sha256-{}", STANDARD.encode(Sha256::digest(bytes)));
    let expected = format!(
        "script-src '{}' '{}'",
        hash(preferences.as_bytes()),
        hash(support)
    );
    let directives: Vec<_> = policy.split(';').map(str::trim).collect();
    let scripts: Vec<_> = directives
        .iter()
        .copied()
        .filter(|directive| directive.starts_with("script-src "))
        .collect();
    assert_eq!(scripts, [expected.as_str()], "{policy}");
    for directive in [
        "default-src 'none'",
        "connect-src 'self'",
        "form-action 'self'",
        "base-uri 'none'",
        "frame-ancestors 'none'",
    ] {
        assert!(directives.contains(&directive), "{policy}");
    }
    let has_script_override = directives
        .iter()
        .any(|d| d.starts_with("script-src-elem ") || d.starts_with("script-src-attr "));
    assert!(!has_script_override);
    assert_eq!(headers["cache-control"], "no-store");
}
