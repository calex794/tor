-- Metadata-only B/G gate for an existing D-authorized exact historical paid edition.
-- Its fact predates a verified conversion. It cannot grant an entitlement,
-- resurrect revoked access, sign an object, or validate an unpublished draft.
CREATE FUNCTION paid_opening_exact_historical_body(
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
    );
$$;
