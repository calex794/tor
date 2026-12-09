-- Proof of an exact PAID -> FREE publication, not access or authorization.
-- No route or job inserts rows. The future B promotion owns the Book/Slot locks,
-- re-verifies bytes through G, attaches the FREE version and debits its live
-- policy in the same transaction. D remains the sole purchase authority.
CREATE TABLE book_paid_opening_transition_receipts (
    free_version_id BIGINT PRIMARY KEY
        REFERENCES book_paid_opening_verified_single_sources(reserved_free_version_id)
        ON DELETE RESTRICT,
    chapter_id BIGINT NOT NULL CHECK (chapter_id > 0),
    paid_version_id BIGINT NOT NULL CHECK (paid_version_id > 0),
    claim_epoch BIGINT NOT NULL CHECK (claim_epoch > 0),
    opened_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    CHECK (paid_version_id <> free_version_id)
);
CREATE INDEX book_paid_opening_transition_receipts_chapter
    ON book_paid_opening_transition_receipts(chapter_id,opened_at);

CREATE FUNCTION guard_book_paid_opening_transition_receipt()
RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.opened_at := clock_timestamp();
    IF NOT EXISTS (
        SELECT 1
        FROM book_paid_opening_preparations p
        JOIN book_paid_free_opening_slots s USING (book_id,policy_revision,target_at)
        JOIN book_paid_opening_verified_single_sources proof
          ON proof.reserved_free_version_id=p.reserved_free_version_id
        JOIN chapters c ON c.id=p.chapter_id AND c.book_id=p.book_id
        JOIN books b ON b.id=c.book_id
        JOIN chapter_publications pub ON pub.chapter_id=c.id AND pub.version_id=proof.reserved_free_version_id
        JOIN chapter_versions prepared_version ON prepared_version.chapter_id=c.id AND prepared_version.id=pub.version_id
        JOIN free_chapter_storage_objects free_blob
          ON free_blob.chapter_id=c.id AND free_blob.version_id=prepared_version.id
          AND free_blob.bucket=proof.bucket AND free_blob.sha256=proof.content_sha256 AND free_blob.size_bytes=proof.size_bytes
        JOIN chapter_encrypted_release_events old_release
          ON old_release.chapter_id=c.id AND old_release.version_id=p.expected_paid_version_id
        JOIN chapter_versions paid
          ON paid.chapter_id=c.id AND paid.id=old_release.version_id AND paid.storage_object_id=old_release.storage_object_id
        JOIN storage_objects cipher
          ON cipher.id=old_release.storage_object_id AND cipher.state='attached'
          AND cipher.object_kind='chapter' AND cipher.codec='gzip'
        WHERE p.reserved_free_version_id=NEW.free_version_id
          AND p.expected_paid_version_id=NEW.paid_version_id AND p.chapter_id=NEW.chapter_id
          AND p.superseded_at IS NULL
          AND s.claim_epoch=NEW.claim_epoch AND s.closed_at IS NULL AND s.policy_invalidated_at IS NULL
          AND s.target_at<=NEW.opened_at AND s.lease_expires_at>NEW.opened_at
          AND s.verified_chapters<s.planned_chapters
          AND b.visibility='public' AND b.visibility_status='active'
          AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
          AND NOT b.admin_hold AND NOT b.is_deleted
          AND c.visibility='public' AND c.access_level='free' AND c.price_amount=0
          AND NOT c.admin_hold AND NOT c.is_deleted
          AND (c.reader_released_at IS NULL OR c.reader_released_at<=NEW.opened_at)
          AND prepared_version.body_markdown IS NULL AND prepared_version.storage_object_id IS NULL
          AND prepared_version.content_sha256=proof.content_sha256 AND cipher.plaintext_sha256=proof.content_sha256
    ) THEN
        RAISE EXCEPTION 'opening receipt requires exact old release and new verified current FREE'
            USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER book_paid_opening_transition_receipt_verified
    BEFORE INSERT ON book_paid_opening_transition_receipts
    FOR EACH ROW EXECUTE FUNCTION guard_book_paid_opening_transition_receipt();

CREATE TRIGGER book_paid_opening_transition_receipt_immutable
    BEFORE UPDATE OR DELETE ON book_paid_opening_transition_receipts
    FOR EACH ROW EXECUTE FUNCTION reject_free_chapter_storage_change();
