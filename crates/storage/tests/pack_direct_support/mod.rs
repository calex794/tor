//! PACK-DIRECT-01: isolated provider capability probe, not a reader grant.
use aws_sdk_s3::{
    presigning::{PresignedRequest, PresigningConfig},
    Client,
};
use std::{
    io::Write,
    process::{Command, Stdio},
    time::{Duration, SystemTime},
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

struct Response {
    status: u16,
    bytes: Vec<u8>,
}

fn curl_get(url: &str, headers: &[(&str, &str)]) -> Response {
    // No URL in process arguments, logs, temporary files or assertion output.
    // Disable curlrc, proxies and redirects; accept only the literal test URL.
    let mut child = Command::new("curl")
        .args([
            "--disable",
            "--config",
            "-",
            "--silent",
            "--noproxy",
            "*",
            "--http1.1",
            "--max-time",
            "10",
            "--connect-timeout",
            "5",
            "--max-filesize",
            "16384",
            "--include",
            "--write-out",
            "%{http_code}",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("curl is required for the provider witness");
    let safe = |value: &str| {
        assert!(
            !value.chars().any(|c| matches!(c, '"' | '\\' | '\r' | '\n')),
            "unexpected curl config character"
        );
    };
    safe(url);
    {
        let mut stdin = child.stdin.take().expect("curl stdin");
        writeln!(stdin, "url = \"{url}\"").expect("write curl config");
        for (name, value) in headers {
            safe(name);
            // If-Range also accepts a quoted ETag. Keep the URL/name guards
            // and escape quotes in header values without accepting control
            // characters or arbitrary curl configuration escapes.
            assert!(!value.chars().any(|c| c.is_control() || c == '\\'));
            let escaped = value.replace('"', "\\\"");
            writeln!(stdin, "header = \"{name}: {escaped}\"").expect("write header");
        }
    }
    let mut output = child.wait_with_output().expect("curl transport");
    assert!(output.status.success(), "provider probe transport failed");
    let length = output.stdout.len();
    assert!(length >= 3, "missing HTTP status");
    let status = std::str::from_utf8(&output.stdout[length - 3..])
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .expect("HTTP status code");
    output.stdout.truncate(length - 3);
    Response {
        status,
        bytes: output.stdout,
    }
}

fn assert_exact(response: Response, frame: &EncryptedPackFrame, expected: &[u8]) {
    assert_eq!(response.status, 206, "signed exact Range must return 206");
    let end = response
        .bytes
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("HTTP header terminator");
    let headers = std::str::from_utf8(&response.bytes[..end]).expect("HTTP headers");
    let mut content_range = None;
    let mut content_length = None;
    for line in headers.lines() {
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-range") {
                assert!(content_range.replace(value.trim()).is_none());
            } else if name.eq_ignore_ascii_case("content-length") {
                assert!(content_length.replace(value.trim()).is_none());
            } else {
                assert!(
                    !name.eq_ignore_ascii_case("content-encoding"),
                    "unexpected transformed ciphertext"
                );
            }
        }
    }
    assert_eq!(content_range, Some(frame.content_range().as_str()));
    assert_eq!(content_length, Some(frame.size().to_string().as_str()));
    let body = &response.bytes[end + 4..];
    frame.verify_ciphertext(body).expect("exact frame digest");
    assert_eq!(body, expected);
}

fn assert_denied(response: Response, case: &str) {
    // 400 is accepted for malformed/signed-header validation failures.
    // Neither an ignored Range (200) nor any partial read (206) is acceptable.
    assert!(
        matches!(response.status, 400 | 403 | 416),
        "{case}: expected denial, got {}",
        response.status
    );
}

async fn signed(
    client: &Client,
    frame: &EncryptedPackFrame,
    config: PresigningConfig,
) -> PresignedRequest {
    let request = client
        .get_object()
        .bucket(frame.target().bucket())
        .key(frame.target().key())
        .range(frame.gateway_range())
        .presigned(config)
        .await
        .unwrap_or_else(|_| panic!("SDK presign failed"));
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
        .expect("SigV4 signed header list")
        .replace("%3B", ";")
        .replace("%3b", ";");
    assert!(
        signed_headers.split(';').any(|name| name == "range"),
        "SDK did not bind Range into SigV4"
    );
    let range = frame.gateway_range();
    assert!(
        request
            .headers()
            .any(|(name, value)| name.eq_ignore_ascii_case("range") && value == range),
        "SDK did not return the signed Range header"
    );
    request
}

pub(super) async fn exercise(client: &Client, bucket: &str, endpoint: &str) {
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
    let store = S3EncryptedPackStore::new(client.clone());
    let verified = store
        .upload_and_verify(&prepared)
        .await
        .unwrap_or_else(|_| panic!("independent encrypted PACK readback failed"));
    let frame = verified.frame(&sources[1].0).unwrap();
    let neighbor = verified.frame(&sources[0].0).unwrap();
    let next = verified.frame(&sources[2].0).unwrap();

    let grant = signed(
        client,
        frame,
        PresigningConfig::expires_in(Duration::from_secs(90)).unwrap(),
    )
    .await;
    let headers: Vec<_> = grant.headers().collect();
    let ordinary: Vec<_> = headers
        .iter()
        .copied()
        .filter(|(name, _)| !name.eq_ignore_ascii_case("range"))
        .collect();
    assert_exact(curl_get(grant.uri(), &headers), frame, &sources[1].1);
    assert_denied(curl_get(grant.uri(), &ordinary), "missing Range");

    let last = prepared.bytes().len() - 1;
    let widened = format!("bytes=0-{last}");
    let first = neighbor.gateway_range();
    let third = next.gateway_range();
    let multiple = format!("{},{}", frame.gateway_range(), &first[6..]);
    for (case, value) in [
        ("other frame", first.as_str()),
        ("next frame", third.as_str()),
        ("whole object range", widened.as_str()),
        ("open ended", "bytes=0-"),
        ("suffix", "bytes=-1"),
        ("multiple ranges", multiple.as_str()),
    ] {
        let mut changed = ordinary.clone();
        changed.push(("Range", value));
        assert_denied(curl_get(grant.uri(), &changed), case);
    }

    let exact = frame.gateway_range();
    for pair in [
        [exact.as_str(), first.as_str()],
        [first.as_str(), exact.as_str()],
    ] {
        let mut duplicate = ordinary.clone();
        duplicate.push(("Range", pair[0]));
        duplicate.push(("Range", pair[1]));
        assert_denied(
            curl_get(grant.uri(), &duplicate),
            "conflicting duplicate Range",
        );
    }
    // RFC 9110 If-Range may turn an otherwise valid Range into a full
    // response when its validator does not match. This header is not part
    // of the original signature. Even if a provider ignores If-Range,
    // a response may contain only the authorized frame, never the PACK.
    for validator in [
        "Thu, 01 Jan 1970 00:00:00 GMT",
        "\"tor-test-nonmatching-etag\"",
    ] {
        let mut conditional = headers.clone();
        conditional.push(("If-Range", validator));
        let response = curl_get(grant.uri(), &conditional);
        match response.status {
            206 => assert_exact(response, frame, &sources[1].1),
            400 | 403 | 412 | 416 => (),
            status => panic!("If-Range must not expand the signed range: HTTP {status}"),
        }
    }

    let injected = format!("{}&range=bytes%3D0-{last}", grant.uri());
    assert_denied(curl_get(&injected, &headers), "injected range query");
    let anonymous = format!("{endpoint}/{bucket}/{}", frame.target().key());
    assert_denied(
        curl_get(&anonymous, &[("Range", &exact)]),
        "anonymous Range",
    );

    let expired = signed(
        client,
        frame,
        PresigningConfig::builder()
            .start_time(SystemTime::now() - Duration::from_secs(300))
            .expires_in(Duration::from_secs(30))
            .build()
            .unwrap(),
    )
    .await;
    let expired_headers: Vec<_> = expired.headers().collect();
    assert_denied(
        curl_get(expired.uri(), &expired_headers),
        "expired signature",
    );

    // Fresh positive control after all negative cases, not a provider outage.
    let fresh = signed(
        client,
        frame,
        PresigningConfig::expires_in(Duration::from_secs(90)).unwrap(),
    )
    .await;
    assert_exact(
        curl_get(fresh.uri(), &fresh.headers().collect::<Vec<_>>()),
        frame,
        &sources[1].1,
    );
    println!("PACK_DIRECT_SIGNED_RANGE_PROVIDER_OK positive=2 negative=12 if_range=2");
}
