//! Synthetic chapter envelopes and authenticated V1-to-V2 wrapper rotation.
#![no_main]
use aes_gcm::{Aes256Gcm, KeyInit, Nonce, aead::{Aead, Payload}};
use flate2::read::GzDecoder;
use libfuzzer_sys::fuzz_target;
use std::io::Read;
use tor_contracts::paid_delivery::{ChapterVersionRef, ObjectId, PositiveId};
use tor_storage::services::crypto::{
    ContentKek, CryptoError, chapter_aad, rewrap_registered_v1_to_v2, seal_chapter,
    sha256_bytes, verify_ciphertext, wrap_aad,
};

const V1: [u8; 32] = [17; 32];
const V2: [u8; 32] = [34; 32];

fn open(key: &[u8], nonce: &[u8; 12], aad: &[u8], bytes: &[u8]) -> Option<Vec<u8>> {
    Aes256Gcm::new_from_slice(key).ok()?.decrypt(
        Nonce::from_slice(nonce), Payload { msg: bytes, aad }
    ).ok()
}

fuzz_target!(|data: &[u8]| {
    let key1 = ContentKek::from_bytes(V1);
    let key2 = ContentKek::from_bytes(V2);
    let object = ObjectId::parse("c0a00000-0001-4000-8000-000000000001").unwrap();
    let other = ObjectId::parse("c0a00000-0001-4000-8000-000000000002").unwrap();
    let version = ChapterVersionRef {
        chapter_id: PositiveId::new(1 + i64::from(data.get(1).copied().unwrap_or_default())).unwrap(),
        version_id: PositiveId::new(2 + i64::from(data.get(2).copied().unwrap_or_default())).unwrap(),
    };
    let nonce = [11; 12];
    let arbitrary = rewrap_registered_v1_to_v2(&object, data, &nonce, &key1, &key2);
    if data.len() == 48 {
        match open(&V1, &nonce, &wrap_aad(&object), data) {
            Some(dek) => {
                let rotated = arbitrary.expect("valid authenticated wrapper");
                assert_eq!(open(&V2, &rotated.wrap_nonce, &wrap_aad(&object), &rotated.wrapped_dek), Some(dek));
            }
            None => assert!(arbitrary.is_err()),
        }
    } else {
        assert!(arbitrary.is_err());
    }

    // Compact synthetic descriptors reach production thresholds while
    // retaining the existing 16 KiB raw input cap and offline wrapper test.
    let text = if let Some(spec) = data.strip_prefix(b"FZC:") {
        let count = 49_999 + usize::from(spec.first().copied().unwrap_or_default() % 3);
        let scalar = match spec.get(1).copied().unwrap_or_default() % 3 {
            0 => "x",
            1 => "界",
            _ => "😀",
        };
        scalar.repeat(count)
    } else {
        String::from_utf8_lossy(data).into_owned()
    };
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let result = seal_chapter(version, object.clone(), &text, &key1);
    // Independent contract constants: do not inherit an erroneous limit
    // from the implementation being checked.
    if normalized.is_empty() || normalized.len() > 200_000
        || normalized.chars().count() > 50_000 {
        assert!(matches!(result, Err(CryptoError::InvalidMaterial)));
        return;
    }
    let sealed = result.expect("valid normalized synthetic chapter");
    assert_eq!(sealed.plaintext_sha256, sha256_bytes(normalized.as_bytes()));
    assert_eq!(sealed.aad, chapter_aad(version, &object, &sealed.plaintext_sha256));
    let hex: String = sealed.plaintext_sha256.iter().map(|byte| format!("{byte:02x}")).collect();
    let expected_aad = format!("tor.encrypted.chapter.v1\n{}\n{}\n{}\n{hex}\n",
        version.chapter_id.get(), version.version_id.get(), object.as_str());
    assert_eq!(sealed.aad, expected_aad.as_bytes());
    assert_eq!(wrap_aad(&object), format!("tor.wrap.v1\n{}\n", object.as_str()).as_bytes());
    assert!(verify_ciphertext(&sealed, &sealed.ciphertext));
    let aad = wrap_aad(&object);
    let dek = open(&V1, &sealed.wrap_nonce, &aad, &sealed.wrapped_dek).unwrap();
    assert_eq!(dek.len(), 32);
    let compressed = open(&dek, &sealed.object_nonce, &sealed.aad, &sealed.ciphertext).unwrap();
    let mut plain = Vec::new();
    GzDecoder::new(compressed.as_slice()).take(200_001).read_to_end(&mut plain).unwrap();
    assert_eq!(plain, normalized.as_bytes());
    assert!(open(&dek, &sealed.object_nonce, b"wrong synthetic AAD", &sealed.ciphertext).is_none());
    let mut modified = sealed.ciphertext.clone();
    modified[0] ^= 1;
    assert!(!verify_ciphertext(&sealed, &modified));
    assert!(open(&dek, &sealed.object_nonce, &sealed.aad, &modified).is_none());

    let rotated = rewrap_registered_v1_to_v2(
        &object, &sealed.wrapped_dek, &sealed.wrap_nonce, &key1, &key2
    ).expect("valid wrapper rotation");
    assert_eq!(rotated.kek_id, "content-kek-v2");
    assert_eq!(rotated.wrapped_dek.len(), 48);
    assert_eq!(open(&V2, &rotated.wrap_nonce, &aad, &rotated.wrapped_dek), Some(dek));
    for (id, from, to) in [
        (&other, &key1, &key2),
        (&object, &key2, &key1),
        (&object, &key1, &key1),
    ] {
        assert!(rewrap_registered_v1_to_v2(id, &sealed.wrapped_dek, &sealed.wrap_nonce, from, to).is_err());
    }
    let mut damaged = sealed.wrapped_dek.clone();
    damaged[0] ^= 1;
    assert!(rewrap_registered_v1_to_v2(&object, &damaged, &sealed.wrap_nonce, &key1, &key2).is_err());
});
