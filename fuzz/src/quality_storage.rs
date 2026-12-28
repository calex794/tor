//! Storage and crypto boundary controls; no real keys or remote services.
use tor_contracts::paid_delivery::{ChapterVersionRef, EncryptedObjectKind, ObjectId, ObjectRef, PositiveId};
use tor_storage::services::{
    crypto::{ContentKek, seal_chapter, sha256_bytes},
    encrypted_pack::{EncryptedPackMember, prepare_encrypted_pack},
};

fn object(id: i64) -> ObjectId {
    ObjectId::parse(&format!("a0000000-0000-4000-8000-{id:012x}")).unwrap()
}

fn member(id: i64) -> (EncryptedPackMember, Vec<u8>) {
    let bytes = vec![1; 17];
    let positive = PositiveId::new(id).unwrap();
    let reference = ObjectRef::new(object(id), EncryptedObjectKind::Chapter, sha256_bytes(&bytes), 17).unwrap();
    (EncryptedPackMember {
        pinned: ChapterVersionRef { chapter_id: positive, version_id: positive },
        object: reference,
    }, bytes)
}

#[test]
fn pack_exact_member_counts() {
    for count in [0, 1, 4096, 4097] {
        let members: Vec<_> = (1..=count).map(member).collect();
        let result = prepare_encrypted_pack("tor-private-ci", &object(9999), &members);
        assert_eq!(result.is_ok(), (1..=4096).contains(&count));
        if let Ok(pack) = result {
            assert_eq!(pack.bytes().len(), usize::try_from(count).unwrap() * 17);
        }
    }
    assert!(prepare_encrypted_pack("public-invalid", &object(9999), &[member(1)]).is_err());
}

#[test]
fn crypto_exact_plaintext_bounds() {
    let kek = ContentKek::from_bytes([17; 32]);
    let version = ChapterVersionRef {
        chapter_id: PositiveId::new(1).unwrap(),
        version_id: PositiveId::new(2).unwrap(),
    };
    for (text, valid) in [
        (String::new(), false),
        ("x".repeat(50_000), true),
        ("x".repeat(50_001), false),
        ("😀".repeat(50_000), true),
        ("😀".repeat(50_001), false),
    ] {
        assert_eq!(seal_chapter(version, object(1), &text, &kek).is_ok(), valid);
    }
}
