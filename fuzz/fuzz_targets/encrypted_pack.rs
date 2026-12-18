//! Offline encrypted PACK inventory, physical ranges and readback integrity.
#![no_main]
use libfuzzer_sys::fuzz_target;
use tor_contracts::paid_delivery::{
    ChapterVersionRef, EncryptedObjectKind, ObjectId, ObjectRef, PositiveId,
};
use tor_storage::services::{
    crypto::sha256_bytes,
    encrypted_pack::{EncryptedPackMember, prepare_encrypted_pack},
};

fn source(input: &[u8], id: i64) -> (EncryptedPackMember, Vec<u8>) {
    let mut bytes = input.to_vec();
    bytes.resize(bytes.len().max(17), 0);
    let positive = PositiveId::new(id).unwrap();
    let object = ObjectRef::new(
        ObjectId::parse(&format!("a0000000-0000-4000-8000-{id:012x}")).unwrap(),
        EncryptedObjectKind::Chapter,
        sha256_bytes(&bytes),
        u64::try_from(bytes.len()).unwrap(),
    )
    .unwrap();
    (
        EncryptedPackMember {
            pinned: ChapterVersionRef {
                chapter_id: positive,
                version_id: positive,
            },
            object,
        },
        bytes,
    )
}

fn check_member_boundary(spec: &[u8]) {
    let count = 4_095 + usize::from(spec.first().copied().unwrap_or_default() % 3);
    let sources: Vec<_> = (1..=count)
        .map(|index| {
            let id = i64::try_from(index).unwrap();
            source(&id.to_le_bytes(), id)
        })
        .collect();
    let pack_id = ObjectId::parse("a0000000-0000-4000-8000-00000000ffff").unwrap();
    let result = prepare_encrypted_pack("tor-private-ci", &pack_id, &sources);
    if count > 4_096 {
        assert!(result.is_err());
    } else {
        let pack = result.expect("valid member-count boundary");
        let expected: Vec<_> = sources.iter().flat_map(|(_, bytes)| bytes.iter().copied()).collect();
        assert_eq!(pack.bytes(), expected.as_slice());
        assert_eq!(pack.target().size(), (count * 17) as u64);
        assert_eq!(pack.target().sha256(), &sha256_bytes(&expected));
        let verified = pack.verify_download(&expected).unwrap();
        // Full downloaded bytes are verified above. Only inspect the
        // endpoints here, avoiding quadratic lookup work at 4096 members.
        for index in [0, count - 1] {
            let (member, bytes) = &sources[index];
            let frame = verified.frame(member).unwrap();
            let start = 17 * index;
            assert_eq!(frame.gateway_range(), format!("bytes={start}-{}", start + 16));
            assert_eq!(frame.content_range(),
                       format!("bytes {start}-{}/{}", start + 16, expected.len()));
            assert_eq!(frame.member(), member);
            frame.verify_ciphertext(bytes).unwrap();
        }
    }
}

fuzz_target!(|data: &[u8]| {
    if let Some(spec) = data.strip_prefix(b"FZP:") {
        check_member_boundary(spec);
        return;
    }
    let count = 2 + usize::from(data.first().copied().unwrap_or_default() % 7);
    let sources: Vec<_> = (0..count)
        .map(|index| {
            let start = data.len() * index / count;
            let end = data.len() * (index + 1) / count;
            source(&data[start..end], i64::try_from(index + 1).unwrap())
        })
        .collect();
    let pack_id = ObjectId::parse("a0000000-0000-4000-8000-000000000003").unwrap();
    let bucket = "tor-private-ci";
    let prepared = prepare_encrypted_pack(bucket, &pack_id, &sources).unwrap();
    let expected: Vec<u8> = sources.iter().flat_map(|(_, bytes)| bytes.iter().copied()).collect();
    assert_eq!(prepared.bytes(), expected.as_slice());
    assert_eq!(prepared.target().size(), u64::try_from(expected.len()).unwrap());
    assert_eq!(prepared.target().sha256(), &sha256_bytes(&expected));

    assert_eq!(prepared.target().id(), &pack_id);
    assert_eq!(prepared.target().bucket(), bucket);
    assert_eq!(prepared.target().key(), format!("private/encrypted-packs/{}.bin", pack_id.as_str()));
    let verified = prepared.verify_download(&expected).unwrap();
    assert_eq!(verified.target(), prepared.target());
    let mut start = 0;
    for (member, bytes) in &sources {
        let frame = verified.frame(member).unwrap();
        let end = start + bytes.len();
        assert_eq!(frame.member(), member);
        assert_eq!(frame.target(), prepared.target());
        assert_eq!(frame.size(), bytes.len() as u64);
        assert!(frame.verify_ciphertext(&bytes[..bytes.len() - 1]).is_err());
        assert_eq!(frame.gateway_range(), format!("bytes={start}-{}", end - 1));
        assert_eq!(
            frame.content_range(),
            format!("bytes {start}-{}/{}", end - 1, expected.len())
        );
        frame.verify_ciphertext(&expected[start..end]).unwrap();
        let mut altered = bytes.clone();
        altered[0] ^= 1;
        assert!(frame.verify_ciphertext(&altered).is_err());
        let mut foreign = member.clone();
        foreign.pinned.version_id = PositiveId::new(99).unwrap();
        assert!(verified.frame(&foreign).is_err());
        start = end;
    }
    let mut damaged = expected.clone();
    let position = usize::from(data.first().copied().unwrap_or_default()) % damaged.len();
    damaged[position] ^= 1;
    assert!(prepared.verify_download(&damaged).is_err());
    assert!(prepared.verify_download(&expected[..expected.len() - 1]).is_err());

    let mut invalid = sources.clone();
    match data.last().copied().unwrap_or_default() % 5 {
        0 => invalid[1].0.pinned.version_id = invalid[0].0.pinned.version_id,
        1 => invalid[1].0.object.object_id = invalid[0].0.object.object_id.clone(),
        2 => invalid[1].0.object.kind = EncryptedObjectKind::ChapterAsset,
        3 => invalid[1].0.object.size_bytes = u64::MAX,
        _ => invalid[1].0.object.sha256_ciphertext[0] ^= 1,
    }
    assert!(prepare_encrypted_pack(bucket, &pack_id, &invalid).is_err());
    let mut zero_digest = sources.clone();
    zero_digest[0].0.object.sha256_ciphertext = [0; 32];
    assert!(prepare_encrypted_pack(bucket, &pack_id, &zero_digest).is_err());
    assert!(prepare_encrypted_pack("public-invalid", &pack_id, &sources).is_err());
});
