//! External FND-02 overwrite controls, only called by the existing isolated
//! empty-bucket probe. No deletes, upload aborts, policy changes or live keys.
use super::{assert_exact_bytes, valid_probe_scope};
use aws_sdk_s3::{
    primitives::ByteStream,
    types::{CompletedMultipartUpload, CompletedPart},
    Client,
};
use tor_storage::services::free_pack_write::PreparedFreePack;

const PAYLOAD: &[u8] = b"synthetic FND02 overwrite negative control";

#[derive(Clone, Copy)]
enum PartSource<'a> {
    Bytes,
    Copy(&'a str),
}

enum BlockedAt {
    Initiation,
    Part,
    Completion,
}

// Only an explicit provider denial is evidence of a blocked operation.
// A timeout, malformed request, missing key or SDK error is not.
fn expected_denial(status: Option<u16>, conditional: bool) -> bool {
    status == Some(403) || (conditional && status == Some(412))
}

async fn check_copy(client: &Client, bucket: &str, key: &str, source: &str, expected: &[u8]) {
    let result = client
        .copy_object()
        .bucket(bucket)
        .key(key)
        .copy_source(source)
        .send()
        .await;
    let status = result.err().and_then(|error| {
        error
            .raw_response()
            .map(|response| response.status().as_u16())
    });
    // Read back even on an unexpected response. Never restore an overwritten
    // target or hide the failure by reuploading the original synthetic bytes.
    assert_exact_bytes(client, bucket, key, expected).await;
    assert!(expected_denial(status, false), "CopyObject must be denied");
}

async fn check_multipart(
    client: &Client,
    bucket: &str,
    key: &str,
    expected: &[u8],
    source: PartSource<'_>,
    conditional: bool,
) -> BlockedAt {
    let start = client
        .create_multipart_upload()
        .bucket(bucket)
        .key(key)
        .send()
        .await;
    let upload_id = match start {
        Ok(value) => value
            .upload_id()
            .filter(|value| !value.is_empty())
            .expect("multipart initiation must return an upload ID")
            .to_owned(),
        Err(error) => {
            let status = error.raw_response().map(|r| r.status().as_u16());
            assert_exact_bytes(client, bucket, key, expected).await;
            assert!(
                expected_denial(status, false),
                "multipart initiation must succeed or be explicitly denied"
            );
            return BlockedAt::Initiation;
        }
    };
    // A permitted initiation can leave an incomplete upload. The operator
    // must account for it using the disposable bucket's separately approved
    // lifecycle. This probe has no cleanup or abort permission.
    let etag = match source {
        PartSource::Bytes => {
            let result = client
                .upload_part()
                .bucket(bucket)
                .key(key)
                .upload_id(&upload_id)
                .part_number(1)
                .body(ByteStream::from_static(PAYLOAD))
                .send()
                .await;
            match result {
                Ok(value) => value
                    .e_tag()
                    .filter(|value| !value.is_empty())
                    .expect("uploaded part must return an ETag")
                    .to_owned(),
                Err(error) => {
                    let status = error.raw_response().map(|r| r.status().as_u16());
                    assert_exact_bytes(client, bucket, key, expected).await;
                    assert!(expected_denial(status, false), "UploadPart not verified");
                    return BlockedAt::Part;
                }
            }
        }
        PartSource::Copy(source) => {
            let result = client
                .upload_part_copy()
                .bucket(bucket)
                .key(key)
                .upload_id(&upload_id)
                .part_number(1)
                .copy_source(source)
                .send()
                .await;
            match result {
                Ok(value) => value
                    .copy_part_result()
                    .and_then(|part| part.e_tag())
                    .filter(|value| !value.is_empty())
                    .expect("copied part must return an ETag")
                    .to_owned(),
                Err(error) => {
                    let status = error.raw_response().map(|r| r.status().as_u16());
                    assert_exact_bytes(client, bucket, key, expected).await;
                    assert!(
                        expected_denial(status, false),
                        "UploadPartCopy not verified"
                    );
                    return BlockedAt::Part;
                }
            }
        }
    };
    let part = CompletedPart::builder().part_number(1).e_tag(etag).build();
    let parts = CompletedMultipartUpload::builder().parts(part).build();
    let request = client
        .complete_multipart_upload()
        .bucket(bucket)
        .key(key)
        .upload_id(upload_id)
        .multipart_upload(parts);
    let request = if conditional {
        request.if_none_match("*")
    } else {
        request
    };
    let status = request.send().await.err().and_then(|error| {
        error
            .raw_response()
            .map(|response| response.status().as_u16())
    });
    assert_exact_bytes(client, bucket, key, expected).await;
    assert!(
        expected_denial(status, conditional),
        "multipart completion must not replace a published target"
    );
    BlockedAt::Completion
}

pub(super) async fn check_alternative_writes(
    client: &Client,
    bucket: &str,
    prepared: &PreparedFreePack,
) {
    // Defense in depth: no arbitrary caller-supplied key, bucket or endpoint.
    assert!(valid_probe_scope(
        "READ_WRITE",
        std::env::var_os("GITHUB_ACTIONS").is_some() || std::env::var_os("CI").is_some(),
        bucket,
    ));
    let target = prepared.target();
    assert_eq!(target.bucket, bucket);
    assert!(target.pack_key.starts_with("private/free-packs/fnd02/"));
    assert!(target.manifest_key.starts_with("private/free-packs/fnd02/"));
    assert_ne!(prepared.pack_bytes(), prepared.manifest_bytes());
    assert_ne!(prepared.pack_bytes(), PAYLOAD);
    assert_ne!(prepared.manifest_bytes(), PAYLOAD);

    let (mut initiation, mut part, mut completion) = (0, 0, 0);
    for (key, source_key, expected) in [
        (
            &target.pack_key,
            &target.manifest_key,
            prepared.pack_bytes(),
        ),
        (
            &target.manifest_key,
            &target.pack_key,
            prepared.manifest_bytes(),
        ),
    ] {
        let source = format!("{bucket}/{source_key}");
        assert_exact_bytes(client, bucket, key, expected).await;
        check_copy(client, bucket, key, &source, expected).await;
        for source in [PartSource::Bytes, PartSource::Copy(&source)] {
            for conditional in [false, true] {
                let blocked_at =
                    check_multipart(client, bucket, key, expected, source, conditional).await;
                match blocked_at {
                    BlockedAt::Initiation => initiation += 1,
                    BlockedAt::Part => part += 1,
                    BlockedAt::Completion => completion += 1,
                }
            }
        }
    }
    assert_eq!(initiation + part + completion, 8);
    println!(
        "FND02_YANDEX_ALTERNATIVE_WRITE_CONTROLS_PASS targets=2 copy=2 \
         multipart_attempts=8 initiation_denied={initiation} part_denied={part} \
         completion_denied={completion} initiated={} cleanup_required={}",
        part + completion,
        part + completion != 0
    );
}

// Invoked by the existing CI-only scope rejection test; no credentials/I/O.
pub(super) fn check_denial_classification() {
    for conditional in [false, true] {
        assert!(expected_denial(Some(403), conditional));
        for status in [None, Some(200), Some(400), Some(404), Some(409), Some(500)] {
            assert!(!expected_denial(status, conditional));
        }
    }
    assert!(expected_denial(Some(412), true));
    assert!(!expected_denial(Some(412), false));
}
