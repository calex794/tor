//! S349: real MinIO isolation for unencrypted immutable FREE chapter files.
#![cfg(feature = "s3")]

use aws_sdk_s3::{
    config::{retry::RetryConfig, BehaviorVersion, Credentials, Region},
    primitives::ByteStream,
    Client,
};
use std::time::Duration;
use tor_storage::{
    domain::provider::StorageError,
    repositories::free_chapter_s3::S3FreeChapterStore,
    services::free_chapter::{
        upload_and_verify, FreeChapterObject, FreeChapterStore, FREE_MARKDOWN_CONTENT_TYPE,
    },
};

#[tokio::test]
#[ignore = "requires disposable loopback MinIO, never a remote provider"]
async fn s349_free_markdown_signed_get_expiry_replay_and_corruption_denial() {
    let endpoint = std::env::var("TOR_TEST_S3_ENDPOINT").expect("local MinIO");
    assert!(
        endpoint.starts_with("http://127.0.0.1:") || endpoint.starts_with("http://localhost:"),
        "never write to a production S3 provider"
    );
    let config = aws_sdk_s3::Config::builder()
        .behavior_version(BehaviorVersion::latest())
        .region(Region::new("us-east-1"))
        .credentials_provider(Credentials::new(
            std::env::var("TOR_TEST_S3_ACCESS_KEY").unwrap(),
            std::env::var("TOR_TEST_S3_SECRET_KEY").unwrap(),
            None,
            None,
            "s349-loopback",
        ))
        .endpoint_url(endpoint.clone())
        .force_path_style(true)
        // Match the runtime S3 client's bounded retries for transport failures.
        .retry_config(RetryConfig::standard())
        .build();
    let client = Client::from_conf(config);
    const BUCKET: &str = "tor-private-free-ci";
    client.create_bucket().bucket(BUCKET).send().await.unwrap();

    let text = "# Глава\n\nПроверяем 😀 中文";
    let object = FreeChapterObject::for_markdown(43001, 53001, text).unwrap();
    let store = S3FreeChapterStore::new(client.clone(), BUCKET.to_owned()).unwrap();
    assert_eq!(
        upload_and_verify(&store, &object, text)
            .await
            .unwrap()
            .object(),
        &object
    );
    assert_eq!(store.get_verified(&object).await.unwrap(), text.as_bytes());
    upload_and_verify(&store, &object, text)
        .await
        .expect("an identical replay must verify the stored edition");

    let other_text = "# Изменённая версия";
    let other = FreeChapterObject::for_markdown(43001, 53001, other_text).unwrap();
    assert_eq!(
        store.put_immutable(&other, other_text.as_bytes()).await,
        Err(StorageError::Conflict),
        "same edition cannot be overwritten"
    );
    assert_eq!(
        upload_and_verify(&store, &other, other_text).await.err(),
        Some(StorageError::Corrupt),
        "replay with changed bytes cannot silently succeed"
    );
    assert_eq!(store.get_verified(&object).await.unwrap(), text.as_bytes());

    // Private S3 is inaccessible without the presigned URL.
    let anonymous = format!("{endpoint}/{BUCKET}/{}", object.key());
    let status = std::process::Command::new("curl")
        .args([
            "--silent",
            "--output",
            "/dev/null",
            "--write-out",
            "%{http_code}",
            &anonymous,
        ])
        .output()
        .unwrap();
    assert!(status.status.success());
    assert_eq!(String::from_utf8(status.stdout).unwrap(), "403");

    // Exercise the same real SINGLE capability before and after expiration.
    // Use the shortest supported test TTL; do not change the reader's TTL.
    let ttl = Duration::from_secs(30);
    let signed = store.presign_verified(&object, ttl).await.unwrap();
    // Anchor after signing, then allow for MinIO's whole-second clock.
    let after_expiry = tokio::time::Instant::now() + ttl + Duration::from_secs(2);
    let url = serde_json::to_value(signed).unwrap();
    let url = url.as_str().unwrap();
    assert!(url.contains("X-Amz-Signature="));
    assert!(url
        .split(['?', '&'])
        .any(|field| field == "X-Amz-Expires=30"));
    let fetched = std::process::Command::new("curl")
        .args(["--disable", "--fail", "--silent", "--max-time", "5", url])
        .output()
        .unwrap();
    assert!(fetched.status.success(), "fresh signed GET failed");
    assert_eq!(fetched.stdout, text.as_bytes());

    tokio::time::sleep_until(after_expiry).await;
    let expired = std::process::Command::new("curl")
        .args([
            "--disable",
            "--silent",
            "--max-time",
            "5",
            "--output",
            "/dev/null",
            "--write-out",
            "%{http_code}",
            url,
        ])
        .output()
        .unwrap();
    assert!(expired.status.success(), "expired GET probe failed");
    assert_eq!(
        expired.stdout, b"403",
        "a new GET must deny the expired URL"
    );
    assert_eq!(
        store.get_verified(&object).await.unwrap(),
        text.as_bytes(),
        "the same object remains available to the authorized store"
    );

    // Real MinIO: identical immutable HEAD evidence is shared by clones.
    // The signing TTL and the complete GET verification are unchanged.
    let cached = store.clone().with_cached_presign();
    let sdk_count = |operation: &str| -> u64 {
        let mut metrics = String::new();
        tor_storage::repositories::chapter_s3_metrics::append_prometheus(&mut metrics);
        let prefix = format!(
            "tor_chapter_s3_sdk_calls_total{{scope=\"free_single\",operation=\"{operation}\"}} "
        );
        metrics
            .lines()
            .find_map(|line| line.strip_prefix(&prefix))
            .unwrap()
            .parse()
            .unwrap()
    };
    let heads_before = sdk_count("head");
    let gets_before = sdk_count("get");
    for _ in 0..100 {
        cached.clone().presign_verified(&object, ttl).await.unwrap();
    }
    let counts = cached.presign_metadata_stats().unwrap();
    assert_eq!(counts.head_probes, 1);
    assert_eq!(counts.cache_hits, 99);
    assert_eq!(sdk_count("head") - heads_before, 1);
    assert_eq!(
        sdk_count("get") - gets_before,
        0,
        "presign is local, not an S3 GET"
    );
    assert!(matches!(
        cached.presign_verified(&other, ttl).await,
        Err(StorageError::Corrupt)
    ));

    // Even a forged Content-Type and checksum metadata cannot conceal
    // wrong bytes when the B publisher requires GET verification.
    client
        .put_object()
        .bucket(BUCKET)
        .key(object.key())
        .content_type(FREE_MARKDOWN_CONTENT_TYPE)
        .metadata("sha256", hex::encode(object.sha256()))
        .body(ByteStream::from(b"tampered bytes".to_vec()))
        .send()
        .await
        .unwrap();
    assert_eq!(
        store.get_verified(&object).await,
        Err(StorageError::Corrupt)
    );
    assert_eq!(
        upload_and_verify(&store, &object, text).await.err(),
        Some(StorageError::Corrupt)
    );
    // Cached signing must never change full GET or raw HEAD evidence.
    assert_eq!(cached.head_matches(&object).await, Ok(false));
    assert_eq!(
        cached.get_verified(&object).await,
        Err(StorageError::Corrupt)
    );
    println!("DIRECT_FREE_CACHED_HEAD_100_TO_1_OK");
}
