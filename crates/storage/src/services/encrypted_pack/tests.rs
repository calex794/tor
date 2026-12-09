use super::*;
use crate::services::crypto::{
    open_registered_paid_chapter, seal_chapter_with_keyring, ContentKek, ContentKeyring,
    EncryptedChapter, RegisteredPaidChapter,
};
use std::sync::Arc;
use tor_contracts::paid_delivery::PositiveId;

fn sealed(version: i64, id: &str, body: &str, ring: &ContentKeyring) -> EncryptedChapter {
    seal_chapter_with_keyring(
        ChapterVersionRef {
            chapter_id: PositiveId::new(version).unwrap(),
            version_id: PositiveId::new(version).unwrap(),
        },
        ObjectId::parse(id).unwrap(),
        body,
        ring,
    )
    .unwrap()
}

fn source(sealed: &EncryptedChapter) -> (EncryptedPackMember, Vec<u8>) {
    (
        EncryptedPackMember {
            pinned: sealed.version,
            object: ObjectRef::new(
                sealed.object_id.clone(),
                EncryptedObjectKind::Chapter,
                sealed.ciphertext_sha256,
                sealed.ciphertext.len() as u64,
            )
            .unwrap(),
        },
        sealed.ciphertext.clone(),
    )
}

fn registry(sealed: &EncryptedChapter) -> RegisteredPaidChapter<'_> {
    RegisteredPaidChapter {
        version: sealed.version,
        object_id: &sealed.object_id,
        ciphertext_len: sealed.ciphertext.len() as u64,
        ciphertext_sha256: &sealed.ciphertext_sha256,
        plaintext_sha256: &sealed.plaintext_sha256,
        object_nonce: &sealed.object_nonce,
        aad: &sealed.aad,
        wrapped_dek: &sealed.wrapped_dek,
        wrap_nonce: &sealed.wrap_nonce,
        kek_id: sealed.kek_id,
    }
}

#[test]
fn existing_envelopes_remain_independently_decryptable_without_resealing() {
    let ring = ContentKeyring::v1_only(Arc::new(ContentKek::from_bytes([7; 32])));
    let first = sealed(1, "ab000000-0000-4000-8000-000000000001", "Neighbor", &ring);
    let second = sealed(
        2,
        "ab000000-0000-4000-8000-000000000002",
        "Exact chapter 😀",
        &ring,
    );
    let sources = [source(&first), source(&second)];
    let id = ObjectId::parse("ab000000-0000-4000-8000-000000000003").unwrap();
    let prepared = prepare_encrypted_pack("tor-private-ci", &id, &sources).unwrap();
    let verified = prepared.verify_download(prepared.bytes()).unwrap();
    let frame = verified.frame(&sources[1].0).unwrap();
    let start = first.ciphertext.len();
    let bytes = &prepared.bytes()[start..];
    assert_eq!(bytes, second.ciphertext);
    frame.verify_ciphertext(bytes).unwrap();
    assert_eq!(
        frame.gateway_range(),
        format!("bytes={}-{}", start, prepared.bytes().len() - 1)
    );
    assert_eq!(
        open_registered_paid_chapter(registry(&second), bytes, &ring)
            .unwrap()
            .as_str(),
        "Exact chapter 😀"
    );
    assert!(open_registered_paid_chapter(registry(&first), bytes, &ring).is_err());
    assert!(frame.verify_ciphertext(&first.ciphertext).is_err());
    assert!(frame.verify_ciphertext(prepared.bytes()).is_err());
    let mut altered = prepared.bytes().to_vec();
    altered[start] ^= 1;
    assert!(prepared.verify_download(&altered).is_err());
    assert!(frame.verify_ciphertext(&altered[start..]).is_err());
    assert!(prepared.verify_download(&altered[..start]).is_err());

    let mut wrong = sources[1].0.clone();
    wrong.pinned = sources[0].0.pinned;
    assert!(verified.frame(&wrong).is_err());
    let mut wrong = sources[1].0.clone();
    wrong.object.sha256_ciphertext[0] ^= 1;
    assert!(verified.frame(&wrong).is_err());
}

#[test]
fn preparation_denies_invalid_inventory_before_assembly() {
    let ring = ContentKeyring::v1_only(Arc::new(ContentKek::from_bytes([8; 32])));
    let sealed = sealed(1, "ab000000-0000-4000-8000-000000000001", "Body", &ring);
    let member = source(&sealed);
    let id = ObjectId::parse("ab000000-0000-4000-8000-000000000003").unwrap();
    assert!(prepare_encrypted_pack("tor-private-ci", &id, &[]).is_err());
    assert!(prepare_encrypted_pack("public-ci", &id, std::slice::from_ref(&member)).is_err());
    assert!(
        prepare_encrypted_pack("tor-private-ci", &id, &[member.clone(), member.clone()]).is_err()
    );
    let mut bad = member.clone();
    bad.0.object.kind = EncryptedObjectKind::ChapterAsset;
    assert!(prepare_encrypted_pack("tor-private-ci", &id, &[bad]).is_err());
    let mut bad = member.clone();
    bad.0.object.size_bytes = MAX_FREE_PACK_BYTES + 1;
    assert!(prepare_encrypted_pack("tor-private-ci", &id, &[bad]).is_err());
    let mut bad = member;
    bad.1[0] ^= 1;
    assert!(prepare_encrypted_pack("tor-private-ci", &id, &[bad]).is_err());
}

#[cfg(feature = "pg")]
#[test]
fn catalog_geometry_rejects_range_overrun_and_integer_overflow() {
    let ring = ContentKeyring::v1_only(Arc::new(ContentKek::from_bytes([9; 32])));
    let sealed = sealed(1, "ab000000-0000-4000-8000-000000000001", "Body", &ring);
    let (member, _) = source(&sealed);
    let id = ObjectId::parse("ab000000-0000-4000-8000-000000000003").unwrap();
    let last_offset = MAX_FREE_PACK_BYTES - member.object.size_bytes;
    let frame_at = |offset| {
        EncryptedPackFrame::from_catalog(
            id.clone(),
            "tor-private-ci".to_owned(),
            MAX_FREE_PACK_BYTES,
            [1; 32],
            member.clone(),
            offset,
        )
    };
    let last = frame_at(last_offset).unwrap();
    assert_eq!(last.last_byte(), MAX_FREE_PACK_BYTES - 1);
    assert!(matches!(
        frame_at(last_offset + 1),
        Err(StorageError::Invalid)
    ));
    assert!(matches!(frame_at(u64::MAX), Err(StorageError::Invalid)));
}
