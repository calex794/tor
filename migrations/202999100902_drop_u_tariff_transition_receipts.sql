-- DROP-U2b: inert same-edition tariff receipt. No writer, entitlement,
-- backfill, conversion change, route, or policy activation.
CREATE TABLE chapter_tariff_transition_receipts (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    book_id BIGINT NOT NULL REFERENCES books(id) ON DELETE RESTRICT,
    owner_user_id BIGINT NOT NULL CHECK (owner_user_id>0),
    ownership_revision BIGINT NOT NULL CHECK (ownership_revision>0),
    chapter_id BIGINT NOT NULL,
    version_id BIGINT NOT NULL,
    object_id UUID NOT NULL REFERENCES storage_objects(id) ON DELETE RESTRICT,
    expected_revision BIGINT NOT NULL CHECK (expected_revision BETWEEN 0 AND 9223372036854775806),
    committed_revision BIGINT NOT NULL CHECK (committed_revision=expected_revision+1),
    old_price_amount BIGINT NOT NULL CHECK (old_price_amount>=0),
    new_price_amount BIGINT NOT NULL CHECK (new_price_amount>=0),
    plaintext_sha256 BYTEA NOT NULL CHECK (octet_length(plaintext_sha256)=32),
    ciphertext_sha256 BYTEA NOT NULL CHECK (octet_length(ciphertext_sha256)=32),
    ciphertext_bytes BIGINT NOT NULL CHECK (ciphertext_bytes>16),
    placement_generation BIGINT NOT NULL CHECK (placement_generation>=0),
    pack_id UUID REFERENCES encrypted_storage_packs(id) ON DELETE RESTRICT,
    command_key TEXT,
    authorization_id BIGINT,
    target_at TIMESTAMPTZ,
    claim_epoch BIGINT,
    recorded_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    FOREIGN KEY (chapter_id,version_id)
        REFERENCES chapter_versions(chapter_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (book_id,authorization_id)
        REFERENCES book_paid_opening_authorizations(book_id,id) ON DELETE RESTRICT,
    FOREIGN KEY (book_id,authorization_id,target_at)
        REFERENCES book_paid_free_opening_slots(book_id,policy_revision,target_at)
        ON DELETE RESTRICT,
    UNIQUE (chapter_id,committed_revision),
    UNIQUE (owner_user_id,command_key),
    UNIQUE (book_id,authorization_id,target_at,chapter_id),
    CHECK ((old_price_amount=0)<>(new_price_amount=0)),
    CHECK (pack_id IS NULL OR placement_generation>0),
    CHECK (
        (command_key IS NOT NULL AND command_key ~ '^[A-Za-z0-9_-]{43}$'
         AND authorization_id IS NULL AND target_at IS NULL AND claim_epoch IS NULL)
        OR
        (command_key IS NULL AND authorization_id IS NOT NULL AND authorization_id>0
         AND target_at IS NOT NULL AND claim_epoch IS NOT NULL AND claim_epoch>0
         AND old_price_amount>0 AND new_price_amount=0)
    )
);

-- This checks the committed-side metadata and provenance only. It is not
-- evidence of actual prior price, remote bytes, live D rights, cap debit,
-- or complete authorization. Future B writer must own the Book fence and
-- apply the CAS, receipt and any cap/outbox updates in one transaction.
CREATE FUNCTION guard_chapter_tariff_transition_receipt()
RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    NEW.recorded_at := clock_timestamp();
    IF NOT EXISTS (
        SELECT 1 FROM books b
        JOIN users u ON u.id=b.owner_user_id AND u.account_state='active'
        JOIN chapters c ON c.book_id=b.id
        JOIN chapter_publications p ON p.chapter_id=c.id AND p.version_id=NEW.version_id
        JOIN chapter_versions v ON v.chapter_id=c.id AND v.id=p.version_id
        JOIN storage_objects o ON o.id=v.storage_object_id
        JOIN chapter_encrypted_release_events r
          ON r.chapter_id=c.id AND r.version_id=v.id AND r.storage_object_id=o.id
        JOIN chapter_reader_manifests m
          ON m.chapter_id=c.id AND m.version_id=v.id
          AND m.storage_object_id=o.id AND m.content_sha256=v.content_sha256
        LEFT JOIN encrypted_edition_placement_selection s
          ON s.chapter_id=c.id AND s.version_id=v.id
        WHERE b.id=NEW.book_id AND b.owner_user_id=NEW.owner_user_id
          AND NEW.ownership_revision=(
              SELECT COALESCE(MAX(e.id)+1,1) FROM book_owner_transfer_events e WHERE e.book_id=b.id
          )
          AND b.visibility='public' AND b.visibility_status='active'
          AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
          AND NOT b.admin_hold AND NOT b.is_deleted
          AND c.id=NEW.chapter_id AND c.visibility='public'
          AND NOT c.admin_hold AND NOT c.is_deleted
          AND (c.reader_released_at IS NULL OR c.reader_released_at<=NEW.recorded_at)
          AND c.edit_revision=NEW.committed_revision AND c.price_amount=NEW.new_price_amount
          AND c.access_level=CASE WHEN NEW.new_price_amount=0 THEN 'free' ELSE 'paid' END
          AND NOT EXISTS (SELECT 1 FROM chapter_working_drafts d WHERE d.chapter_id=c.id)
          AND v.body_markdown IS NULL AND v.content_sha256=NEW.plaintext_sha256
          AND o.id=NEW.object_id AND o.plaintext_sha256=NEW.plaintext_sha256
          AND o.sha256_ciphertext=NEW.ciphertext_sha256 AND o.size_bytes=NEW.ciphertext_bytes
          AND o.state='attached' AND o.object_kind='chapter' AND o.codec='gzip'
          AND o.verified_at IS NOT NULL AND o.attached_at IS NOT NULL
          AND o.object_key='private/chapter-versions/' || o.id::text || '.enc'
          AND o.object_aad=convert_to(
              'tor.encrypted.chapter.v1' || E'\n' || c.id::text || E'\n' ||
              v.id::text || E'\n' || o.id::text || E'\n' ||
              encode(v.content_sha256,'hex') || E'\n','UTF8')
          AND NOT EXISTS (SELECT 1 FROM free_chapter_storage_objects f
              WHERE f.chapter_id=c.id AND f.version_id=v.id)
          AND NOT EXISTS (SELECT 1 FROM free_edition_active_storage a
              WHERE a.chapter_id=c.id AND a.version_id=v.id)
          AND NOT EXISTS (SELECT 1 FROM chapter_version_assets a
              WHERE a.chapter_id=c.id AND a.version_id=v.id)
          AND COALESCE(s.generation,0)=NEW.placement_generation
          AND s.pack_id IS NOT DISTINCT FROM NEW.pack_id
          AND (s.generation IS NULL OR s.object_id=o.id)
          AND (NEW.pack_id IS NULL OR EXISTS (
              SELECT 1 FROM encrypted_storage_pack_members f
              JOIN encrypted_storage_packs pack ON pack.id=f.pack_id
              WHERE f.pack_id=NEW.pack_id AND f.chapter_id=c.id AND f.version_id=v.id
                AND f.object_id=o.id AND f.frame_bytes=o.size_bytes
                AND f.ciphertext_sha256=o.sha256_ciphertext AND pack.bucket=o.bucket))
    ) THEN
        RAISE EXCEPTION 'tariff receipt requires exact current encrypted metadata'
            USING ERRCODE='23514';
    END IF;
    IF NEW.authorization_id IS NOT NULL AND NOT EXISTS (
        SELECT 1 FROM book_paid_free_opening_slots s
        JOIN book_paid_opening_authorizations a
          ON a.book_id=s.book_id AND a.id=s.policy_revision
        JOIN book_paid_opening_execution_caps cap
          ON cap.book_id=a.book_id AND cap.policy_revision=a.id AND cap.authorization_id=a.id
        WHERE s.book_id=NEW.book_id AND a.id=NEW.authorization_id
          AND a.owner_user_id=NEW.owner_user_id AND a.ownership_revision=NEW.ownership_revision
          AND s.target_at=NEW.target_at AND s.claim_epoch=NEW.claim_epoch
          AND s.target_at<=NEW.recorded_at AND s.lease_expires_at>NEW.recorded_at
          AND s.closed_at IS NULL AND s.policy_invalidated_at IS NULL
          AND s.verified_chapters<s.planned_chapters AND cap.enabled AND cap.remaining_openings<>0
    ) THEN
        RAISE EXCEPTION 'tariff receipt requires live bound opening slot'
            USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END;
$$;
CREATE TRIGGER chapter_tariff_receipt_exact
    BEFORE INSERT ON chapter_tariff_transition_receipts FOR EACH ROW
    EXECUTE FUNCTION guard_chapter_tariff_transition_receipt();

CREATE FUNCTION reject_chapter_tariff_receipt_mutation()
RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'immutable chapter tariff receipt' USING ERRCODE='23514';
END;
$$;
CREATE TRIGGER chapter_tariff_receipt_immutable
    BEFORE UPDATE OR DELETE ON chapter_tariff_transition_receipts FOR EACH ROW
    EXECUTE FUNCTION reject_chapter_tariff_receipt_mutation();
CREATE TRIGGER chapter_tariff_receipt_no_truncate
    BEFORE TRUNCATE ON chapter_tariff_transition_receipts FOR EACH STATEMENT
    EXECUTE FUNCTION reject_chapter_tariff_receipt_mutation();

COMMENT ON TABLE chapter_tariff_transition_receipts IS
    'DROP-U2b inactive same-edition tariff event; never an entitlement or publication receipt.';
