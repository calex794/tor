//! Synthetic in-memory FREE PACK proof, range planning and exact Zstd decode.
#![no_main]
use libfuzzer_sys::fuzz_target;
use tor_fuzz::synthetic_body;
use tor_storage::services::{
    crypto::sha256_bytes,
    free_chapter::FreeChapterObject,
    free_pack_proof::{PackProofTarget, verify_full_pack},
    free_pack_read::decode_exact_frame,
    free_placement::{FreePhysicalPlacement, PackMetadata, ValidatedPackReference, plan_after_acl},
};

struct Fixture {
    target: PackProofTarget,
    editions: Vec<FreeChapterObject>,
    bodies: Vec<String>,
    pack: Vec<u8>,
    sidecar: Vec<u8>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

// Independently construct a standard single-segment Zstd frame with one raw
// block. The bounded ASCII fixture needs no compression-library dependency.
fn raw_frame(body: &[u8]) -> Vec<u8> {
    assert!((1..=255).contains(&body.len()));
    let mut encoded = vec![0x28, 0xb5, 0x2f, 0xfd, 0x20, body.len() as u8];
    let last_raw_block = ((body.len() as u32) << 3) | 1;
    encoded.extend_from_slice(&last_raw_block.to_le_bytes()[..3]);
    encoded.extend_from_slice(body);
    encoded
}

fn fixture(data: &[u8]) -> Fixture {
    let count = 1 + usize::from(data.first().copied().unwrap_or_default() % 4);
    let mut pack = Vec::new();
    let mut table = Vec::new();
    let mut entries = Vec::new();
    let mut editions = Vec::new();
    let mut bodies = Vec::new();
    for index in 0..count {
        let start = data.len() * index / count;
        let end = data.len() * (index + 1) / count;
        let body = format!("Chapter {index} {}", synthetic_body(&data[start..end]));
        let chapter = index as i64 + 1;
        let version = chapter + 100;
        let edition = FreeChapterObject::for_markdown(chapter, version, &body).unwrap();
        let encoded = raw_frame(body.as_bytes());
        entries.push(format!(
            r#"{{"edition_id":"{chapter}:{version}","frame":{index},"offset":{},"encoded_bytes":{},"raw_bytes":{},"sha256":"{}"}}"#,
            pack.len(), encoded.len(), body.len(), hex(edition.sha256())
        ));
        table.extend_from_slice(&(encoded.len() as u32).to_le_bytes());
        table.extend_from_slice(&(body.len() as u32).to_le_bytes());
        pack.extend_from_slice(&encoded);
        editions.push(edition);
        bodies.push(body);
    }
    let seek = pack.len();
    pack.extend_from_slice(&0x184d2a5e_u32.to_le_bytes());
    pack.extend_from_slice(&(table.len() as u32 + 9).to_le_bytes());
    pack.extend_from_slice(&table);
    pack.extend_from_slice(&(count as u32).to_le_bytes());
    pack.push(0);
    pack.extend_from_slice(&0x8f92eab1_u32.to_le_bytes());
    let pack_sha256 = sha256_bytes(&pack);
    let sidecar = format!(
        r#"{{"format":"tor-store-public-seekable-zstd","manifest_version":1,"zstd_seekable_version":"0.1.0","pack_sha256":"{}","pack_encoded_bytes":{},"seek_table_offset":{seek},"seek_table_bytes":{},"frames":{count},"entries":[{}]}}"#,
        hex(&pack_sha256), pack.len(), pack.len() - seek, entries.join(",")
    ).into_bytes();
    let target = PackProofTarget {
        bucket: "tor-private-fuzz-ci".into(),
        pack_key: "private/free-packs/ci/synthetic-proof.zst".into(),
        manifest_key: "private/free-packs/ci/synthetic-proof.manifest.json".into(),
        pack_sha256,
        manifest_sha256: sha256_bytes(&sidecar),
        pack_bytes: pack.len() as u64,
        manifest_bytes: sidecar.len() as u64,
        seek_table_start: seek as u64,
    };
    Fixture { target, editions, bodies, pack, sidecar }
}

fn check_valid(f: &Fixture, data: &[u8]) {
    let proof = verify_full_pack(&f.target, &f.editions, &f.pack, &f.sidecar).unwrap();
    let receipt = proof.placement_receipt();
    assert_eq!(proof.frames().len(), f.editions.len());
    assert_eq!(receipt.frames.len(), f.editions.len());
    assert_eq!(proof.target().pack_key, f.target.pack_key);
    assert_eq!(receipt.target.pack_sha256, f.target.pack_sha256);
    assert_eq!(receipt.target.manifest_sha256, f.target.manifest_sha256);
    let mut offset = 0;
    for (index, frame) in proof.frames().iter().enumerate() {
        let edition = &f.editions[index];
        let body = f.bodies[index].as_bytes();
        let encoded = raw_frame(body);
        let end = offset + encoded.len();
        assert_eq!(frame.edition(), edition);
        assert_eq!(frame.metadata().frame_offset, offset as u64);
        assert_eq!(frame.metadata().frame_bytes, encoded.len() as u64);
        assert_eq!(frame.gateway_range(), format!("bytes={offset}-{}", end - 1));
        assert_eq!(decode_exact_frame(frame, &f.pack[offset..end]).unwrap(), body);
        let entry = &receipt.frames[index];
        assert_eq!(entry.chapter_id, edition.chapter_id());
        assert_eq!(entry.version_id, edition.version_id());
        assert_eq!(entry.content_sha256, *edition.sha256());
        assert_eq!(entry.size_bytes, body.len() as u64);
        assert_eq!(entry.frame_offset, offset as u64);
        assert_eq!(entry.frame_bytes, encoded.len() as u64);
        let plan = plan_after_acl(edition, FreePhysicalPlacement::Pack(frame.clone())).unwrap();
        assert!(plan.direct_single_object().is_err());
        assert_eq!(plan.pack_frame(), Some(frame));
        let single = plan_after_acl(edition, FreePhysicalPlacement::Single(edition.clone())).unwrap();
        assert_eq!(single.direct_single_object().unwrap(), edition);
        assert!(single.pack_frame().is_none());
        let foreign = FreeChapterObject::for_markdown(999, 999, &f.bodies[index]).unwrap();
        assert!(plan_after_acl(&foreign, FreePhysicalPlacement::Pack(frame.clone())).is_err());
        assert!(plan_after_acl(&foreign, FreePhysicalPlacement::Single(edition.clone())).is_err());
        assert!(decode_exact_frame(frame, &encoded[..encoded.len() - 1]).is_err());
        offset = end;
    }
    assert_eq!(offset as u64, f.target.seek_table_start);
    let frame = &proof.frames()[0];
    let mut invalid = frame.metadata().clone();
    match data.get(1).copied().unwrap_or_default() % 6 {
        0 => invalid.frame_offset = u64::MAX,
        1 => invalid.frame_bytes = 0,
        2 => invalid.seek_table_start = 0,
        3 => invalid.key = "invalid-synthetic-key".into(),
        4 => invalid.pack_sha256 = [0; 32],
        _ => invalid.bucket = "public-invalid".into(),
    }
    assert!(ValidatedPackReference::new(frame.edition().clone(), invalid).is_err());
}

fn check_corrupt(f: &Fixture, data: &[u8]) {
    let mut target = f.target.clone();
    let mut pack = f.pack.clone();
    let mut sidecar = String::from_utf8(f.sidecar.clone()).unwrap();
    let mut editions = f.editions.clone();
    match data.last().copied().unwrap_or_default() % 10 {
        0 => target.bucket = "public-invalid".into(),
        1 => target.manifest_key = "invalid-synthetic-manifest".into(),
        2 => sidecar = sidecar.replacen("\"frames\":", "\"frames\":0,\"frames\":", 1),
        3 => sidecar = sidecar.replacen("\"edition_id\":\"1:101\"", "\"edition_id\":\"999:999\"", 1),
        4 => sidecar = sidecar.replacen("\"offset\":0", "\"offset\":1", 1),
        5 => *pack.last_mut().unwrap() ^= 1,
        6 => {
            let start = target.seek_table_start as usize + 8;
            pack[start..start + 4].fill(0);
        }
        7 => pack[9] ^= 1,
        8 => editions[0] = FreeChapterObject::for_markdown(1, 101, "different synthetic body").unwrap(),
        _ => sidecar = sidecar.replacen("\"manifest_version\":1", "\"manifest_version\":2", 1),
    }
    // Recompute physical digests to reach structural and semantic checks
    // instead of having every altered fixture stop at the first hash check.
    let new_hash = sha256_bytes(&pack);
    sidecar = sidecar.replacen(&hex(&target.pack_sha256), &hex(&new_hash), 1);
    target.pack_sha256 = new_hash;
    target.manifest_bytes = sidecar.len() as u64;
    target.manifest_sha256 = sha256_bytes(sidecar.as_bytes());
    assert!(verify_full_pack(&target, &editions, &pack, sidecar.as_bytes()).is_err());
}

fn check_raw_frame(f: &Fixture, data: &[u8]) {
    if data.is_empty() {
        return;
    }
    let frame_bytes = data.len() as u64;
    let metadata = PackMetadata {
        bucket: f.target.bucket.clone(),
        key: f.target.pack_key.clone(),
        pack_bytes: frame_bytes + 25,
        seek_table_start: frame_bytes,
        frame_offset: 0,
        frame_bytes,
        pack_sha256: [1; 32],
        manifest_sha256: [2; 32],
    };
    let frame = ValidatedPackReference::new(f.editions[0].clone(), metadata).unwrap();
    if let Ok(decoded) = decode_exact_frame(&frame, data) {
        assert_eq!(decoded, f.bodies[0].as_bytes());
    }
}

fuzz_target!(|data: &[u8]| {
    let f = fixture(data);
    check_valid(&f, data);
    // The independently trusted digest must reject an otherwise valid
    // sidecar, even when its size, syntax and all frame facts are unchanged.
    let mut wrong_authority = f.target.clone();
    wrong_authority.manifest_sha256[0] ^= 1;
    if wrong_authority.manifest_sha256 == [0; 32] {
        wrong_authority.manifest_sha256[1] = 1;
    }
    assert!(verify_full_pack(&wrong_authority, &f.editions, &f.pack, &f.sidecar).is_err());
    let mut wrong_pack = f.target.clone();
    wrong_pack.pack_sha256[0] ^= 1;
    if wrong_pack.pack_sha256 == [0; 32] {
        wrong_pack.pack_sha256[1] = 1;
    }
    assert!(verify_full_pack(&wrong_pack, &f.editions, &f.pack, &f.sidecar).is_err());
    check_corrupt(&f, data);
    check_raw_frame(&f, data);
});
