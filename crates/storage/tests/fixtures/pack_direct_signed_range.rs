//! PACK-DIRECT-01: no production changes, credential forwarding or real chapters.
//! Use the production encrypted PACK builder and independent readback;
//! give the isolated HTTP client only the signed URL, headers and test bytes.
use aws_sdk_s3::{
    presigning::{PresignedRequest, PresigningConfig},
    Client,
};
use std::{
    io::Write as _,
    process::{Command, Stdio},
    time::Duration,
};
use tor_contracts::paid_delivery::{
    ChapterVersionRef, EncryptedObjectKind, ObjectId, ObjectRef, PositiveId,
};
use tor_storage::{
    repositories::encrypted_pack_s3::S3EncryptedPackStore,
    services::{
        crypto::{seal_chapter, ContentKek},
        encrypted_pack::{prepare_encrypted_pack, EncryptedPackFrame, EncryptedPackMember},
    },
};

async fn sign(client: &Client, frame: &EncryptedPackFrame, ttl: u64) -> PresignedRequest {
    let config = PresigningConfig::expires_in(Duration::from_secs(ttl)).unwrap();
    client
        .get_object()
        .bucket(frame.target().bucket())
        .key(frame.target().key())
        .range(frame.gateway_range())
        .presigned(config)
        .await
        .unwrap_or_else(|_| panic!("SDK signed Range creation failed"))
}

struct Witness<'a> {
    frame: &'a EncryptedPackFrame,
    expected: &'a [u8],
    start: usize,
    end: usize,
    total: usize,
}

async fn exercise(
    signed: PresignedRequest,
    endpoint: &str,
    witness: &Witness<'_>,
    mode: &str,
    virtual_host: bool,
) {
    // No URL in process arguments, logs, assertion diffs, or artifacts.
    // The subprocess receives no AWS credentials or proxy configuration.
    let wire = serde_json::json!({
        "method": signed.method(),
        "url": signed.uri(),
        "headers": signed.headers().collect::<Vec<_>>(),
        "endpoint": endpoint,
        "bucket": witness.frame.target().bucket(),
        "key": witness.frame.target().key(),
        "addressing": if virtual_host { "virtual-host" } else { "path" },
        "start": witness.start,
        "end": witness.end,
        "total": witness.total,
        "allowed": hex::encode(witness.expected),
        "sha256": hex::encode(witness.frame.member().object.sha256_ciphertext),
        "mode": mode,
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
        let success = child
            .wait()
            .expect("probe subprocess wait failed")
            .success();
        written && success
    })
    .await
    .expect("probe subprocess worker failed");
    assert!(passed, "signed Range provider acceptance failed");
}

pub(super) async fn verify(
    client: &Client,
    endpoint: &str,
    bucket: &str,
    virtual_host_client: Option<&Client>,
) {
    // All three independently encrypted chapters are synthetic, in a new
    // disposable private bucket. Never use a production object or key.
    let kek = ContentKek::from_bytes([61; 32]);
    let sources: Vec<_> = (1..=3)
        .map(|n| {
            let pinned = ChapterVersionRef {
                chapter_id: PositiveId::new(n).unwrap(),
                version_id: PositiveId::new(n).unwrap(),
            };
            let id = ObjectId::parse(&format!("bd000000-0000-4000-8000-{n:012}")).unwrap();
            let sealed = seal_chapter(pinned, id, &format!("Synthetic chapter {n}"), &kek)
                .expect("synthetic encrypted fixture");
            let object = ObjectRef::new(
                sealed.object_id.clone(),
                EncryptedObjectKind::Chapter,
                sealed.ciphertext_sha256,
                sealed.ciphertext.len() as u64,
            )
            .unwrap();
            (EncryptedPackMember { pinned, object }, sealed.ciphertext)
        })
        .collect();
    let pack_id = ObjectId::parse("bd000000-0000-4000-8000-000000000004").unwrap();
    let prepared = prepare_encrypted_pack(bucket, &pack_id, &sources).unwrap();
    let verified = S3EncryptedPackStore::new(client.clone())
        .upload_and_verify(&prepared)
        .await
        .unwrap_or_else(|_| panic!("independent encrypted PACK readback failed"));
    let frame = verified.frame(&sources[1].0).unwrap();
    let expected = sources[1].1.as_slice();
    frame.verify_ciphertext(expected).expect("frame digest");
    let start = sources[0].1.len();
    let end = start + expected.len() - 1;
    let total = prepared.bytes().len();
    assert!(start > 0 && end + 1 < total);
    assert_eq!(frame.gateway_range(), format!("bytes={start}-{end}"));
    assert_eq!(
        frame.content_range(),
        format!("bytes {start}-{end}/{total}")
    );
    let witness = Witness {
        frame,
        expected,
        start,
        end,
        total,
    };
    // Both address forms refer to the same independently verified object.
    // The second client only signs GET; it never uploads another fixture.
    for (reader, virtual_host) in std::iter::once((client, false))
        .chain(virtual_host_client.map(|reader| (reader, true)))
    {
        exercise(
            sign(reader, frame, 90).await,
            endpoint,
            &witness,
            "full",
            virtual_host,
        )
        .await;
        exercise(
            sign(reader, frame, 10).await,
            endpoint,
            &witness,
            "expiry",
            virtual_host,
        )
        .await;
        // A fresh grant after expiry rules out an endpoint outage.
        exercise(
            sign(reader, frame, 90).await,
            endpoint,
            &witness,
            "positive",
            virtual_host,
        )
        .await;
        if virtual_host {
            println!("PACK_DIRECT_VIRTUAL_HOST_RANGE_PASS");
        } else {
            println!("PACK_DIRECT_PATH_RANGE_PASS");
        }
    }
}
