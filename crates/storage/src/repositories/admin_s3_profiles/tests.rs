use super::*;
#[test]
fn connection_proof_binds_all_fields_without_ambiguous_concatenation() {
    let first = connection_intent_digest("bucket-a", "access-a", "secret-a");
    assert_ne!(
        first,
        connection_intent_digest("bucket-b", "access-a", "secret-a")
    );
    assert_ne!(
        first,
        connection_intent_digest("bucket-a", "access-b", "secret-a")
    );
    assert_ne!(
        first,
        connection_intent_digest("bucket-a", "access-a", "secret-b")
    );
    assert_ne!(
        connection_intent_digest("ab", "c", "d"),
        connection_intent_digest("a", "bc", "d")
    );
}

#[test]
fn validate_yandex_bucket_and_keys_without_network() {
    assert!(valid_bucket("tore"));
    for bad in [
        "",
        "ab",
        "a..b",
        "UPPER",
        "bucket/path",
        "192.168.1.1",
        "bad bucket",
    ] {
        assert!(!valid_bucket(bad), "{bad}");
    }
    assert!(valid_access_key("ABCD12345678"));
    assert!(valid_secret_key("abcdef0123456789"));
    assert!(!valid_secret_key("bad\nsecret with spaces"));
}
#[test]
fn credential_envelope_preserves_exact_maximum_key_lengths() {
    let key = [11_u8; 32];
    let bucket = "ci-disposable";
    let access = "A".repeat(128);
    let secret = "b".repeat(256);
    let (nonce, ciphertext) = encrypt(&key, bucket, &access, &secret).unwrap();
    assert_eq!(ciphertext.len(), 402);
    let loaded = decode_candidate(
        &key,
        bucket.to_owned(),
        &nonce,
        &ciphertext,
        ENVELOPE_VERSION,
    )
    .unwrap();
    assert!(loaded.access_key_id() == access);
    assert!(loaded.secret_access_key() == secret);
    assert!(matches!(
        encrypt(&key, bucket, &"A".repeat(129), &secret),
        Err(AdminS3Error::Invalid)
    ));
    assert!(matches!(
        encrypt(&key, bucket, &access, &"b".repeat(257)),
        Err(AdminS3Error::Invalid)
    ));
}

#[test]
fn aes_256_gcm_binds_ciphertext_to_profile_and_detects_tampering() {
    let key = [11_u8; 32];
    let bucket = "ci-disposable";
    let access = "AKID12345678";
    let secret = "not-the-real-secret-value";
    let (nonce, ciphertext) = encrypt(&key, bucket, access, secret).unwrap();
    assert!(!String::from_utf8_lossy(&ciphertext).contains(secret));
    let decode = |key, bucket: &str, nonce: &[u8], ciphertext: &[u8], version| {
        decode_candidate(key, bucket.to_owned(), nonce, ciphertext, version)
    };
    let loaded = decode(&key, bucket, &nonce, &ciphertext, ENVELOPE_VERSION).unwrap();
    assert_eq!(loaded.bucket(), bucket);
    assert_eq!(loaded.revision(), nonce);
    assert!(loaded.access_key_id() == access);
    assert!(loaded.secret_access_key() == secret);
    assert!(decode(&[12_u8; 32], bucket, &nonce, &ciphertext, 2).is_err());
    assert!(decode(&key, "other-bucket", &nonce, &ciphertext, 2).is_err());
    assert!(decode(&key, bucket, &nonce[..11], &ciphertext, 2).is_err());
    assert!(decode(&key, bucket, &nonce, &ciphertext, 1).is_err());
    let mut modified = ciphertext;
    modified[0] ^= 1;
    assert!(decode(&key, bucket, &nonce, &modified, 2).is_err());
    let (rotated, _) = encrypt(&key, bucket, access, secret).unwrap();
    assert_ne!(nonce, rotated);
}
