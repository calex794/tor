//! Explicit positive/negative controls, independent of random campaign discovery.
use std::time::Duration;
use tor_contracts::{
    guest_prefix::GuestPrefix,
    paid_delivery::{ObjectId, PositiveId, SecretValue, validate_signed_get_ttl},
    reader_manifest::{ReaderVersionManifestV1, reader_blocks},
    reader_text::{ProtectedRenderError, render, render_protected},
};

#[test]
fn delivery_exact_boundaries() {
    for value in [i64::MIN, -1, 0, 1, i64::MAX] {
        assert_eq!(PositiveId::new(value).is_ok(), value > 0);
    }
    for (ttl, valid) in [
        (Duration::new(29, 999_999_999), false),
        (Duration::from_secs(30), true),
        (Duration::from_secs(120), true),
        (Duration::new(120, 1), false),
    ] {
        assert_eq!(validate_signed_get_ttl(ttl).is_ok(), valid);
    }
    for length in [0, 1, 4096, 4097] {
        assert_eq!(SecretValue::new("x".repeat(length)).is_ok(), (1..=4096).contains(&length));
    }
    assert!(ObjectId::parse("a0000000-0000-4000-8000-000000000001").is_ok());
    assert!(ObjectId::parse("A0000000-0000-4000-8000-000000000001").is_err());
}

#[test]
fn manifest_exact_block_and_utf16_boundaries() {
    for (paragraphs, expected) in [(199, 199), (200, 200), (201, 101)] {
        let text = vec!["x"; paragraphs].join("\n\n");
        assert_eq!(reader_blocks(&text).len(), expected);
    }
    for units in [99_999, 100_000, 100_001] {
        let mut text = "😀".repeat(units / 2);
        if units % 2 != 0 { text.push('a'); }
        let manifest = ReaderVersionManifestV1::from_markdown(&text);
        assert_eq!(manifest.is_some(), units <= 100_000);
        if let Some(m) = manifest {
            let end = i32::try_from(units).unwrap();
            assert!(m.is_completed_place(1, end));
            assert!(!m.valid_place(1, end + 1));
        }
    }
    assert!(ReaderVersionManifestV1::from_markdown(" \n\n ").is_none());
}

#[test]
fn preview_positive_negative_and_length_controls() {
    assert!(render("[label](https://example.invalid/path)").contains("<a href="));
    for url in ["//example.invalid", "javascript:synthetic", "https://.invalid", "https://user@example.invalid", "https://example.invalid/a b"] {
        assert!(!render(&format!("[label]({url})")).contains("<a href="));
    }
    assert!(matches!(render_protected("x", &|_| None), Err(ProtectedRenderError::UnsupportedCodepoint(_))));
    assert_eq!(render_protected("x", &|_| Some('x')), Err(ProtectedRenderError::InvalidMapping));
    assert!(render_protected(&"x".repeat(50_000), &|_| Some('\u{e000}')).is_ok());
    assert_eq!(render_protected(&"x".repeat(50_001), &|_| Some('\u{e000}')), Err(ProtectedRenderError::SourceTooLong));
    let plain = "abcdefghij";
    let projection = GuestPrefix::from_source(plain).unwrap();
    assert_eq!(projection.excerpt(10).unwrap(), "a");
    assert_eq!(projection.excerpt(50).unwrap(), "abcde");
    assert!(projection.excerpt(51).is_err());
    assert!(GuestPrefix::from_source("<example>literal</example>").is_err());
    assert!(GuestPrefix::from_source(&"x".repeat(50_001)).is_err());
}
