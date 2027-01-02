//! PACK-DIRECT-02/03: isolated real Chromium -> private MinIO signed Range.
//! No production route, no live PG mutation, no credentials sent to browser.
use super::*;
use aws_sdk_s3::presigning::PresigningConfig;
use std::process::Stdio;
use tor_contracts::paid_delivery::{EncryptedObjectKind, ObjectRef};
use tor_storage::{
    repositories::encrypted_pack_s3::S3EncryptedPackStore,
    services::{
        crypto::wrap_aad,
        encrypted_pack::{prepare_encrypted_pack, EncryptedPackMember},
    },
};

#[tokio::test]
#[ignore = "requires existing disposable paid E2E Chromium and MinIO lane"]
async fn pack_direct_02_chromium_range_and_webcrypto() {
    assert_eq!(env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(env::var("TOR_TEST_S3_ENDPOINT").as_deref(), Ok(ENDPOINT));
    assert_eq!(ENDPOINT, "http://127.0.0.1:9000");
    assert_eq!(ORIGIN, "http://127.0.0.1:3098");
    const PROBE_BUCKET: &str = "tor-private-pack-browser-ci";
    let client = Client::from_conf(
        aws_sdk_s3::Config::builder()
            .behavior_version(BehaviorVersion::latest())
            .region(Region::new("us-east-1"))
            .credentials_provider(Credentials::new(
                env::var("TOR_TEST_S3_ACCESS_KEY").unwrap(),
                env::var("TOR_TEST_S3_SECRET_KEY").unwrap(),
                None,
                None,
                "pack-direct-browser-loopback",
            ))
            .endpoint_url(ENDPOINT)
            .force_path_style(true)
            .retry_config(RetryConfig::standard().with_max_attempts(1))
            .build(),
    );
    client
        .create_bucket()
        .bucket(PROBE_BUCKET)
        .send()
        .await
        .unwrap_or_else(|_| panic!("disposable browser bucket creation failed"));

    // This KEK is synthetic and known only to the fixture and the Node
    // witness. Only the middle edition's unwrapped DEK goes to Chromium.
    let kek = ContentKek::from_bytes([61; 32]);
    let texts = [
        "Synthetic left private chapter",
        "Разрешённая глава PACK 😀 中文\n\nТочный текст",
        "Synthetic right private chapter",
    ];
    let sealed: Vec<_> = texts
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let n = (i + 1) as i64;
            let pinned = ChapterVersionRef {
                chapter_id: PositiveId::new(n).unwrap(),
                version_id: PositiveId::new(n + 10).unwrap(),
            };
            let id = ObjectId::parse(&format!("bd010000-0000-4000-8000-{n:012}")).unwrap();
            seal_chapter(pinned, id, text, &kek).expect("synthetic chapter")
        })
        .collect();
    let sources: Vec<_> = sealed
        .iter()
        .map(|entry| {
            let object = ObjectRef::new(
                entry.object_id.clone(),
                EncryptedObjectKind::Chapter,
                entry.ciphertext_sha256,
                entry.ciphertext.len() as u64,
            )
            .unwrap();
            (
                EncryptedPackMember {
                    pinned: entry.version,
                    object,
                },
                entry.ciphertext.clone(),
            )
        })
        .collect();
    let pack_id = ObjectId::parse("bd010000-0000-4000-8000-000000000004").unwrap();
    let prepared = prepare_encrypted_pack(PROBE_BUCKET, &pack_id, &sources).unwrap();
    let proof = S3EncryptedPackStore::new(client.clone())
        .upload_and_verify(&prepared)
        .await
        .unwrap_or_else(|_| panic!("independent encrypted PACK readback failed"));
    let frame = proof.frame(&sources[1].0).unwrap();
    let neighbor = proof.frame(&sources[0].0).unwrap();
    let signed = client
        .get_object()
        .bucket(frame.target().bucket())
        .key(frame.target().key())
        .range(frame.gateway_range())
        .presigned(PresigningConfig::expires_in(Duration::from_secs(90)).unwrap())
        .await
        .unwrap_or_else(|_| panic!("SDK signed Range creation failed"));
    let chosen = &sealed[1];
    let payload = json!({
        "mode": "synthetic",
        "chapter": chosen.version.chapter_id.wire(),
        "version": chosen.version.version_id.wire(),
        "object": chosen.object_id.as_str(),
        "method": signed.method(),
        "url": signed.uri(),
        "headers": signed.headers().collect::<Vec<_>>(),
        "range": frame.gateway_range(),
        "neighbor_range": neighbor.gateway_range(),
        "content_range": frame.content_range(),
        "size": frame.size(),
        "cipher_sha256": hex::encode(chosen.ciphertext_sha256),
        "plain_sha256": hex::encode(chosen.plaintext_sha256),
        "nonce": hex::encode(chosen.object_nonce),
        "aad": hex::encode(&chosen.aad),
        "wrapped_dek": hex::encode(&chosen.wrapped_dek),
        "wrap_nonce": hex::encode(chosen.wrap_nonce),
        "wrap_aad": hex::encode(wrap_aad(&chosen.object_id)),
        "text": texts[1],
    });
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/pack_direct_browser.cjs");
    let output = tokio::task::spawn_blocking(move || {
        let mut command = Command::new("timeout");
        command
            .args(["-k", "5s", "120s", "node"])
            .arg(script)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for name in ["PATH", "HOME", "PLAYWRIGHT_BROWSERS_PATH"] {
            if let Some(value) = env::var_os(name) {
                command.env(name, value);
            }
        }
        let mut child = command
            .spawn()
            .expect("existing Node and Chromium acceptance environment");
        {
            let mut input = child.stdin.take().unwrap();
            serde_json::to_writer(&mut input, &payload).unwrap();
        }
        child.wait_with_output().unwrap()
    })
    .await
    .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    // Only the witness's fixed status markers and counts may enter CI logs.
    for line in stdout.lines() {
        if line.starts_with("PACK_DIRECT_BROWSER_")
            && line
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b" _=".contains(&b))
        {
            println!("{line}");
        }
    }
    assert!(
        output.status.success(),
        "PACK direct Chromium witness failed"
    );
    assert!(stdout
        .lines()
        .any(|line| line == "PACK_DIRECT_BROWSER_PASS"));
    println!("PACK_DIRECT_BROWSER_SYNTHETIC_OK");
}
