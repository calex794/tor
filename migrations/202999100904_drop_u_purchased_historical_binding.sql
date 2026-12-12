-- DROP-U2d1: metadata-only B/G historical binding for the new tariff journal.
-- Preserve the existing conversion predicate. A real paid-to-free receipt
-- also anchors already released exact editions, never a later draft/version.
-- This predicate is NOT an entitlement: D still resolves an authenticated,
-- non-revoked purchase independently, before and after each verified read.
CREATE OR REPLACE FUNCTION paid_opening_exact_historical_body(
    target_chapter BIGINT,
    target_version BIGINT,
    target_object UUID
) RETURNS BOOLEAN LANGUAGE sql STABLE AS $$
    SELECT EXISTS (
        SELECT 1
        FROM book_paid_opening_transition_receipts opening
        JOIN chapter_encrypted_release_events released
          ON released.chapter_id=opening.chapter_id
          AND released.version_id=target_version
          AND released.storage_object_id=target_object
          AND released.created_at<=opening.opened_at
        JOIN chapter_versions v ON v.chapter_id=released.chapter_id
          AND v.id=released.version_id AND v.storage_object_id=released.storage_object_id
        JOIN storage_objects cipher ON cipher.id=v.storage_object_id
          AND cipher.state='attached' AND cipher.object_kind='chapter' AND cipher.codec='gzip'
        WHERE opening.chapter_id=target_chapter
    ) OR EXISTS (
        SELECT 1
        FROM chapter_tariff_transition_receipts opening
        JOIN chapter_encrypted_release_events released
          ON released.chapter_id=opening.chapter_id
          AND released.version_id=target_version
          AND released.storage_object_id=target_object
          AND released.created_at<=opening.recorded_at
        JOIN chapter_versions v ON v.chapter_id=released.chapter_id
          AND v.id=released.version_id AND v.storage_object_id=released.storage_object_id
        JOIN storage_objects cipher ON cipher.id=v.storage_object_id
          AND cipher.state='attached' AND cipher.object_kind='chapter' AND cipher.codec='gzip'
          AND cipher.plaintext_sha256=v.content_sha256
          AND cipher.verified_at IS NOT NULL AND cipher.attached_at IS NOT NULL
        WHERE opening.chapter_id=target_chapter
          AND opening.old_price_amount>0 AND opening.new_price_amount=0
          AND (
            opening.version_id<>target_version OR (
              opening.object_id=target_object
              AND opening.plaintext_sha256=v.content_sha256
              AND opening.ciphertext_sha256=cipher.sha256_ciphertext
              AND opening.ciphertext_bytes=cipher.size_bytes
            )
          )
    );
$$;
