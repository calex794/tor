//! Canonical IDs, delivery metadata, TTL and secret Debug contracts.
#![no_main]
use libfuzzer_sys::fuzz_target;
use std::time::Duration;
use tor_contracts::paid_delivery::{
    AssetDeliveryGrant, ChapterVersionRef, ContentCodec, DeliveryGrant, EncryptedObjectKind,
    GrantedContent, ObjectId, ObjectRef, PositiveId, SecretValue, validate_signed_get_ttl,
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

fn synthetic_content(codec: ContentCodec, id: u8) -> GrantedContent {
    GrantedContent {
        ciphertext_url: SecretValue::new(format!("https://example.invalid/synthetic-secret-url/{id}")).unwrap(),
        object_sha256: "ab".repeat(32),
        cipher: "aes-256-gcm",
        codec: codec.wire(),
        nonce_b64u: "synthetic-nonce".into(),
        aad_b64u: "synthetic-aad".into(),
        dek_b64u: SecretValue::new(format!("synthetic-secret-dek-{id}")).unwrap(),
    }
}

fn check_grants(data: &[u8]) {
    let chapter = 1 + i64::from(data.first().copied().unwrap_or_default());
    let version = 1000 + i64::from(data.get(1).copied().unwrap_or_default());
    let pinned = ChapterVersionRef {
        chapter_id: PositiveId::new(chapter).unwrap(),
        version_id: PositiveId::new(version).unwrap(),
    };
    assert_eq!(ContentCodec::Gzip.wire(), "gzip");
    assert_eq!(ContentCodec::None.wire(), "none");
    let expires = "2030-01-01T00:00:00Z";
    let count = data.get(2).copied().unwrap_or_default() % 4;
    let grant = DeliveryGrant::for_pinned_version(
        pinned, expires.into(), synthetic_content(ContentCodec::Gzip, 0),
        (0..count).map(|id| synthetic_content(ContentCodec::None, id + 1)).collect(),
    );
    assert_eq!(grant.schema, "tor.paid_delivery.v1");
    assert_eq!(grant.chapter_id, chapter.to_string());
    assert_eq!(grant.version_id, version.to_string());
    assert_eq!(grant.expires_at, expires);
    assert_eq!(grant.protected_mode, "pua_v1");
    assert_eq!(grant.assets.len(), usize::from(count));
    assert_eq!(grant.content.codec, "gzip");
    assert!(grant.assets.iter().all(|asset| asset.codec == "none"));
    let object = ObjectId::parse(&format!("a0000000-0000-4000-8000-{version:012x}")).unwrap();
    let asset = AssetDeliveryGrant::for_pinned_asset(
        pinned, &object, expires.into(), synthetic_content(ContentCodec::None, 0),
    );
    assert_eq!(asset.schema, "tor.paid_asset_delivery.v1");
    assert_eq!(asset.chapter_id, chapter.to_string());
    assert_eq!(asset.version_id, version.to_string());
    assert_eq!(asset.object_id, object.as_str());
    assert_eq!(asset.expires_at, expires);
    assert_eq!(asset.content.codec, "none");
    for debug in [format!("{grant:?}"), format!("{asset:?}")] {
        assert!(debug.contains("[REDACTED]"));
        assert!(!debug.contains("synthetic-secret-url"));
        assert!(!debug.contains("synthetic-secret-dek"));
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
    check_grants(data);
});
