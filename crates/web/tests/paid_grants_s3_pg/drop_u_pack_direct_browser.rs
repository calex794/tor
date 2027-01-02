//! PACK-DIRECT-03: browser capability experiment on the existing disposable
//! PG18/MinIO catalog fixture. This is not a TOR reader grant or a route.
use super::*;
use aws_sdk_s3::presigning::PresigningConfig;
use std::process::Stdio;
use tor_contracts::paid_delivery::{EncryptedObjectRef, PrivateObjectDeliveryPort};
use tor_storage::services::{crypto::sha256_bytes, encrypted_pack::EncryptedPackFrame};

pub(super) async fn verify(
    client: &Client,
    delivery: &PgPrivateDelivery<S3PrivateStore>,
    encrypted: &EncryptedObjectRef,
    frame: &EncryptedPackFrame,
) {
    assert_eq!(env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(env::var("TOR_TEST_S3_ENDPOINT").as_deref(), Ok(ENDPOINT));
    assert_eq!(&encrypted.object, &frame.member().object);
    assert_eq!(frame.target().bucket(), STORE);

    // Only the synthetic catalog member, while its original SINGLE is
    // selected. Reuse the registered DEK opener, never export a KEK or
    // neighbor key. The original signed SINGLE URL is not sent to Chromium.
    let grant = delivery
        .grant_verified_object(encrypted, Duration::from_secs(90))
        .await
        .expect("disposable SINGLE fixture key");
    let mut content = serde_json::to_value(grant).unwrap();
    assert!(content
        .as_object_mut()
        .unwrap()
        .remove("ciphertext_url")
        .is_some());

    let request = client
        .get_object()
        .bucket(frame.target().bucket())
        .key(frame.target().key())
        .range(frame.gateway_range())
        .presigned(PresigningConfig::expires_in(Duration::from_secs(90)).unwrap())
        .await
        .unwrap_or_else(|_| panic!("test signed Range creation failed"));
    assert_eq!(request.method(), "GET");
    let signed_headers = request
        .uri()
        .split('?')
        .nth(1)
        .and_then(|query| {
            query
                .split('&')
                .find_map(|part| part.strip_prefix("X-Amz-SignedHeaders="))
        })
        .expect("signed header list")
        .replace("%3B", ";")
        .replace("%3b", ";");
    assert_eq!(signed_headers, "host;range");
    let range = frame.gateway_range();
    assert!(request
        .headers()
        .any(|(name, value)| name.eq_ignore_ascii_case("range") && value == range));

    let expected = "PACK catalog member 2 😀";
    let fixture = json!({
        "mode": "catalog",
        "expected_text": expected,
        "neighbor_range": "bytes=0-0",
        "url": request.uri(),
        "path": format!("/{}/{}", frame.target().bucket(), frame.target().key()),
        "range": range,
        "content_range": frame.content_range(),
        "size": frame.size(),
        "content": content,
        "chapter": frame.member().pinned.chapter_id.wire(),
        "version": frame.member().pinned.version_id.wire(),
        "object": encrypted.object.object_id.as_str(),
        "plaintext_sha256": hex::encode(sha256_bytes(expected.as_bytes())),
    });
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/pack_direct_browser.cjs");
    let output = tokio::task::spawn_blocking(move || {
        let mut command = Command::new("timeout");
        command
            .args(["-k", "5s", "75s", "node"])
            .arg(script)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // Browser binary lookup only; no cloud credentials or proxy settings.
        for name in ["PATH", "HOME", "PLAYWRIGHT_BROWSERS_PATH"] {
            if let Some(value) = env::var_os(name) {
                command.env(name, value);
            }
        }
        let mut child = command.spawn().expect("start isolated Chromium witness");
        {
            let mut input = child.stdin.take().unwrap();
            serde_json::to_writer(&mut input, &fixture).expect("fixture stdin");
        }
        child.wait_with_output().expect("Chromium witness exit")
    })
    .await
    .expect("Chromium witness worker");
    let log = String::from_utf8_lossy(&output.stdout);
    // The script emits fixed stage/marker strings only, never URL/keys.
    for line in log.lines() {
        if line.starts_with("PACK_DIRECT_BROWSER_STAGE ") {
            println!("{line}");
        }
    }
    assert!(
        output.status.success(),
        "signed PACK Chromium witness failed"
    );
    assert!(log.lines().any(|line| line == "PACK_DIRECT_BROWSER_PASS"));
    println!("PACK_DIRECT_BROWSER_PASS");
    println!("PACK_DIRECT_BROWSER_CATALOG_OK");
}
