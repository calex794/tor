//! PACK-DIRECT-01: no production code, credential forwarding or real chapters.
//! Use the locked AWS SDK to sign a Range before giving a credential-free
//! HTTP client only the resulting URL and required headers.
use aws_sdk_s3::{
    presigning::{PresignedRequest, PresigningConfig},
    primitives::ByteStream,
    Client,
};
use std::{
    io::Write as _,
    process::{Command, Stdio},
    time::Duration,
};
use tokio::io::AsyncReadExt;

const BYTES: &[u8] = b"LEFT-PRIVATE-01|ALLOWED-FRAME-02|RIGHT-PRIVATE-03";
const ALLOWED: &[u8] = b"ALLOWED-FRAME-02";
const START: usize = b"LEFT-PRIVATE-01|".len();
const END: usize = START + ALLOWED.len() - 1;

async fn sign(client: &Client, bucket: &str, key: &str, ttl: u64) -> PresignedRequest {
    let config = PresigningConfig::expires_in(Duration::from_secs(ttl)).unwrap();
    client
        .get_object()
        .bucket(bucket)
        .key(key)
        .range(format!("bytes={START}-{END}"))
        .presigned(config)
        .await
        .unwrap_or_else(|_| panic!("SDK signed Range creation failed"))
}

async fn exercise(
    signed: PresignedRequest,
    endpoint: &str,
    bucket: &str,
    key: &str,
    expiry_only: bool,
) {
    // No URL in process arguments, logs, assertion diffs, or artifacts.
    // The subprocess receives no AWS credentials or proxy configuration.
    let wire = serde_json::json!({
        "method": signed.method(),
        "url": signed.uri(),
        "headers": signed.headers().collect::<Vec<_>>(),
        "endpoint": endpoint,
        "path": format!("/{bucket}/{key}"),
        "start": START,
        "end": END,
        "total": BYTES.len(),
        "allowed": hex::encode(ALLOWED),
        "expiry_only": expiry_only,
    });
    let passed = tokio::task::spawn_blocking(move || {
        let mut child = Command::new("timeout")
            .args([
                "-k",
                "5s",
                "120s",
                "python3",
                "-I",
                "-c",
                include_str!("pack_direct_signed_range_http.py"),
            ])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::piped())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("install python3 and timeout on the isolated probe host");
        let written = {
            let mut stdin = child.stdin.take().expect("piped stdin");
            serde_json::to_writer(&mut stdin, &wire).is_ok() && stdin.flush().is_ok()
        };
        let success = child.wait().expect("probe subprocess wait failed").success();
        written && success
    })
    .await
    .expect("probe subprocess worker failed");
    assert!(passed, "signed Range provider acceptance failed");
}

pub(super) async fn verify(client: &Client, endpoint: &str, bucket: &str, key: &str) {
    // Only the two disposable test entry points may call this helper.
    // A positive authorized full read proves the neighboring bytes exist.
    client
        .put_object()
        .bucket(bucket)
        .key(key)
        .content_type("application/octet-stream")
        .cache_control("private, no-store")
        .if_none_match("*")
        .body(ByteStream::from_static(BYTES))
        .send()
        .await
        .unwrap_or_else(|_| panic!("synthetic conditional PUT failed"));
    let response = client
        .get_object()
        .bucket(bucket)
        .key(key)
        .send()
        .await
        .unwrap_or_else(|_| panic!("synthetic full read failed"));
    assert_eq!(response.content_length(), Some(BYTES.len() as i64));
    let mut bytes = Vec::new();
    let read = response
        .body
        .into_async_read()
        .take(BYTES.len() as u64 + 1)
        .read_to_end(&mut bytes)
        .await;
    assert!(read.is_ok());
    assert_eq!(bytes, BYTES);
    exercise(sign(client, bucket, key, 90).await, endpoint, bucket, key, false).await;
    exercise(sign(client, bucket, key, 10).await, endpoint, bucket, key, true).await;
}
