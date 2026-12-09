//! Uses the existing real MinIO lane, without touching any live store.
use super::{test_client, ByteStream, Command};
use tor_contracts::paid_delivery::{
    ChapterVersionRef, EncryptedObjectKind, ObjectId, ObjectRef, PositiveId,
};
use tor_storage::{
    repositories::encrypted_pack_s3::{response_metadata_matches, S3EncryptedPackStore},
    services::{
        crypto::{seal_chapter, ContentKek},
        encrypted_pack::{prepare_encrypted_pack, EncryptedPackMember},
    },
};

#[tokio::test]
#[ignore = "requires disposable 127.0.0.1 MinIO, no remote provider"]
async fn drop_u_encrypted_pack_exact_private_range_and_immutable_retry() {
    let (client, endpoint) = test_client();
    const BUCKET: &str = "tor-private-drop-u-pack-ci";
    client.create_bucket().bucket(BUCKET).send().await.unwrap();
    let kek = ContentKek::from_bytes([21; 32]);
    let sources: Vec<_> = [1, 2]
        .into_iter()
        .map(|n| {
            let pinned = ChapterVersionRef {
                chapter_id: PositiveId::new(n).unwrap(),
                version_id: PositiveId::new(n).unwrap(),
            };
            let id = ObjectId::parse(&format!("af000000-0000-4000-8000-{n:012}")).unwrap();
            let sealed = seal_chapter(pinned, id, &format!("Chapter {n} 😀"), &kek).unwrap();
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
    let id = ObjectId::parse("af000000-0000-4000-8000-000000000003").unwrap();
    let prepared = prepare_encrypted_pack(BUCKET, &id, &sources).unwrap();
    let store = S3EncryptedPackStore::new(client.clone());
    let verified = store.upload_and_verify(&prepared).await.unwrap();
    let repeated = store.upload_and_verify(&prepared).await.unwrap();
    let frame = verified.frame(&sources[1].0).unwrap();
    assert_eq!(frame, repeated.frame(&sources[1].0).unwrap());
    assert_eq!(store.fetch_frame(frame).await.unwrap(), sources[1].1);
    assert_eq!(
        store
            .fetch_frame(verified.frame(&sources[0].0).unwrap())
            .await
            .unwrap(),
        sources[0].1
    );
    assert!(!response_metadata_matches(
        frame,
        None,
        Some(prepared.bytes().len() as i64),
        None,
    ));
    let range = frame.content_range();
    let frame_length = i64::try_from(frame.size()).unwrap();
    assert!(response_metadata_matches(
        frame,
        Some(&range),
        Some(frame_length),
        None,
    ));
    for invalid in [
        None,
        Some(-1),
        Some(0),
        Some(frame_length + 1),
        Some(i64::MAX),
    ] {
        assert!(!response_metadata_matches(
            frame,
            Some(&range),
            invalid,
            None
        ));
    }
    assert!(!response_metadata_matches(
        frame,
        Some(&range),
        Some(frame.size() as i64),
        Some("gzip"),
    ));

    let anonymous = format!("{endpoint}/{BUCKET}/{}", prepared.target().key());
    let curl = Command::new("curl")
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
    assert!(curl.status.success());
    assert_eq!(curl.stdout, b"403");

    // Corrupt the disposable fixture directly, never via the immutable writer.
    let mut corrupted = prepared.bytes().to_vec();
    corrupted[sources[0].1.len()] ^= 1;
    client
        .put_object()
        .bucket(BUCKET)
        .key(prepared.target().key())
        .metadata("sha256", hex::encode(prepared.target().sha256()))
        .body(ByteStream::from(corrupted))
        .send()
        .await
        .unwrap();
    assert!(store.fetch_frame(frame).await.is_err());
    assert!(store.upload_and_verify(&prepared).await.is_err());
    // An unchanged neighboring frame is still independently verifiable.
    assert_eq!(
        store
            .fetch_frame(verified.frame(&sources[0].0).unwrap())
            .await
            .unwrap(),
        sources[0].1
    );
    println!("DROP_U_ENCRYPTED_PACK_PRIVATE_RANGE_OK");
}
