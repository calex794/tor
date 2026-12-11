//! Canonical IDs, delivery metadata, TTL and secret Debug contracts.
#![no_main]
use libfuzzer_sys::fuzz_target;
use std::time::Duration;
use tor_contracts::paid_delivery::{
    EncryptedObjectKind, ObjectId, ObjectRef, PositiveId, SecretValue, validate_signed_get_ttl,
};

fn canonical_id(raw: &str) -> bool {
    let parts: Vec<_> = raw.split('-').collect();
    parts.len() == 5
        && parts.iter().zip([8, 4, 4, 4, 12]).all(|(part, size)| {
            part.len() == size
                && part
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        })
}

fn delivery_metadata(data: &[u8]) {
    let mut numeric = [0; 8];
    let len = data.len().min(numeric.len());
    numeric[..len].copy_from_slice(&data[..len]);
    let value = i64::from_le_bytes(numeric);
    let id = PositiveId::new(value);
    assert_eq!(id.is_ok(), value > 0);
    if let Ok(id) = id {
        assert_eq!(id.get(), value);
        assert_eq!(id.wire(), value.to_string());
    }

    let size = u64::from_le_bytes(numeric);
    let seconds = size % 241;
    let mut fraction = [0; 4];
    for (dst, src) in fraction.iter_mut().zip(data.iter().skip(8)) {
        *dst = *src;
    }
    let nanos = u32::from_le_bytes(fraction) % 1_000_000_000;
    let ttl = Duration::new(seconds, nanos);
    assert_eq!(
        validate_signed_get_ttl(ttl).is_ok(),
        ttl >= Duration::from_secs(30) && ttl <= Duration::from_secs(120)
    );
    let mut digest = [0; 32];
    let len = data.len().min(digest.len());
    digest[..len].copy_from_slice(&data[..len]);
    let object = ObjectId::parse("a0000000-0000-4000-8000-000000000001").unwrap();
    let kind = if data.get(12).copied().unwrap_or_default() % 2 == 0 {
        EncryptedObjectKind::Chapter
    } else {
        EncryptedObjectKind::ChapterAsset
    };
    let result = ObjectRef::new(object, kind, digest, size);
    assert_eq!(result.is_ok(), size >= 17 && digest != [0; 32]);
    if let Ok(reference) = result {
        assert_eq!(reference.kind, kind);
        assert_eq!(reference.size_bytes, size);
        assert_eq!(reference.sha256_ciphertext, digest);
    }
}

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let id = ObjectId::parse(&text);
    assert_eq!(id.is_ok(), canonical_id(&text));
    if let Ok(id) = id {
        assert_eq!(id.as_str(), text.as_ref());
    }
    let secret = SecretValue::new(text.to_string());
    assert_eq!(secret.is_ok(), !text.is_empty() && text.len() <= 4096);
    if let Ok(secret) = secret {
        assert_eq!(format!("{secret:?}"), "[REDACTED]");
    }
    delivery_metadata(data);
});
