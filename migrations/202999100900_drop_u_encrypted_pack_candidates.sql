-- DROP-U1n: additive INACTIVE ciphertext PACK candidate inventory.
-- No rewrite of storage_objects, no new entitlement, no active pointer.
-- Real provider readback is G's responsibility; SQL checks exact identity,
-- complete range geometry, and immutable receipt metadata, not S3 bytes.

CREATE TABLE encrypted_storage_packs (
    id UUID PRIMARY KEY,
    bucket TEXT NOT NULL CHECK (
        bucket ~ '^[a-z][a-z0-9-]{1,61}[a-z0-9]$'
        AND bucket NOT LIKE 'public%' AND position('--' in bucket)=0
    ),
    object_key TEXT NOT NULL UNIQUE CHECK (
        object_key='private/encrypted-packs/' || id::text || '.bin'
    ),
    pack_bytes BIGINT NOT NULL CHECK (pack_bytes BETWEEN 17 AND 16777216),
    pack_sha256 BYTEA NOT NULL CHECK (
        octet_length(pack_sha256)=32
        AND pack_sha256<>decode(repeat('00',32),'hex')
    ),
    member_count INTEGER NOT NULL CHECK (member_count BETWEEN 1 AND 4096),
    recorded_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);

CREATE TABLE encrypted_storage_pack_members (
    pack_id UUID NOT NULL REFERENCES encrypted_storage_packs(id) ON DELETE RESTRICT,
    ordinal INTEGER NOT NULL CHECK (ordinal BETWEEN 1 AND 4096),
    chapter_id BIGINT NOT NULL,
    version_id BIGINT NOT NULL,
    object_id UUID NOT NULL REFERENCES storage_objects(id) ON DELETE RESTRICT,
    frame_offset BIGINT NOT NULL CHECK (frame_offset BETWEEN 0 AND 16777215),
    frame_bytes BIGINT NOT NULL CHECK (frame_bytes BETWEEN 17 AND 16777216),
    ciphertext_sha256 BYTEA NOT NULL CHECK (octet_length(ciphertext_sha256)=32),
    PRIMARY KEY (pack_id,ordinal),
    UNIQUE (pack_id,version_id),
    UNIQUE (pack_id,object_id),
    FOREIGN KEY (chapter_id,version_id)
        REFERENCES chapter_versions(chapter_id,id) ON DELETE RESTRICT,
    CHECK (frame_offset+frame_bytes<=16777216)
);
CREATE INDEX encrypted_storage_pack_members_edition_idx
    ON encrypted_storage_pack_members(chapter_id,version_id);
CREATE INDEX encrypted_storage_pack_members_object_idx
    ON encrypted_storage_pack_members(object_id);

CREATE FUNCTION guard_encrypted_pack_member()
RETURNS TRIGGER LANGUAGE plpgsql AS $$
DECLARE
    parent_pack encrypted_storage_packs%ROWTYPE;
BEGIN
    SELECT * INTO parent_pack FROM encrypted_storage_packs
    WHERE id=NEW.pack_id FOR NO KEY UPDATE;
    IF NOT FOUND OR NEW.ordinal>parent_pack.member_count
        OR NEW.frame_offset+NEW.frame_bytes>parent_pack.pack_bytes THEN
        RAISE EXCEPTION 'encrypted PACK member outside candidate bounds'
            USING ERRCODE='23514';
    END IF;
    -- The exact bodyless immutable edition, G registry and publication
    -- receipts must agree. Physical storage is independent of current tariff.
    IF NOT EXISTS (
        SELECT 1 FROM chapter_versions v
        JOIN storage_objects o ON o.id=v.storage_object_id
        JOIN chapter_encrypted_release_events r
          ON r.chapter_id=v.chapter_id AND r.version_id=v.id AND r.storage_object_id=o.id
        JOIN chapter_reader_manifests m
          ON m.chapter_id=v.chapter_id AND m.version_id=v.id
          AND m.storage_object_id=o.id AND m.content_sha256=v.content_sha256
        WHERE v.chapter_id=NEW.chapter_id AND v.id=NEW.version_id
          AND o.id=NEW.object_id AND v.body_markdown IS NULL
          AND o.bucket=parent_pack.bucket AND o.state='attached'
          AND o.object_kind='chapter' AND o.codec='gzip'
          AND o.verified_at IS NOT NULL AND o.attached_at IS NOT NULL
          AND o.size_bytes=NEW.frame_bytes AND o.sha256_ciphertext=NEW.ciphertext_sha256
          AND o.plaintext_sha256=v.content_sha256
          AND o.object_aad=convert_to(
              'tor.encrypted.chapter.v1' || E'\n' ||
              v.chapter_id::text || E'\n' || v.id::text || E'\n' ||
              o.id::text || E'\n' || encode(v.content_sha256,'hex') || E'\n','UTF8')
    ) THEN
        RAISE EXCEPTION 'encrypted PACK member must match exact released registry object'
            USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END;
$$;
CREATE TRIGGER encrypted_pack_member_exact
    BEFORE INSERT ON encrypted_storage_pack_members FOR EACH ROW
    EXECUTE FUNCTION guard_encrypted_pack_member();

-- At transaction commit the immutable candidate must be complete, ordered,
-- gapless and nonoverlapping. The header's bounded ordinal range and unique
-- ordinals prevent any additional rows once this proof has passed.
CREATE FUNCTION require_complete_encrypted_pack()
RETURNS TRIGGER LANGUAGE plpgsql AS $$
DECLARE
    complete BOOLEAN;
BEGIN
    SELECT count(*)=NEW.member_count
        AND COALESCE(sum(frame_bytes),0)=NEW.pack_bytes
        AND COALESCE(bool_and(frame_offset=expected_offset),false)
    INTO complete
    FROM (
        SELECT frame_offset,frame_bytes,
            COALESCE(sum(frame_bytes) OVER (
                ORDER BY ordinal ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING
            ),0) AS expected_offset
        FROM encrypted_storage_pack_members WHERE pack_id=NEW.id
    ) frames;
    IF NOT complete THEN
        RAISE EXCEPTION 'encrypted PACK candidate must cover the complete byte range'
            USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END;
$$;
CREATE CONSTRAINT TRIGGER encrypted_pack_complete
    AFTER INSERT ON encrypted_storage_packs DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION require_complete_encrypted_pack();

CREATE FUNCTION reject_encrypted_pack_mutation()
RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'immutable encrypted PACK candidate'
        USING ERRCODE='23514';
END;
$$;
CREATE TRIGGER encrypted_pack_immutable
    BEFORE UPDATE OR DELETE ON encrypted_storage_packs FOR EACH ROW
    EXECUTE FUNCTION reject_encrypted_pack_mutation();
CREATE TRIGGER encrypted_pack_member_immutable
    BEFORE UPDATE OR DELETE ON encrypted_storage_pack_members FOR EACH ROW
    EXECUTE FUNCTION reject_encrypted_pack_mutation();
CREATE TRIGGER encrypted_pack_no_truncate
    BEFORE TRUNCATE ON encrypted_storage_packs FOR EACH STATEMENT
    EXECUTE FUNCTION reject_encrypted_pack_mutation();
CREATE TRIGGER encrypted_pack_member_no_truncate
    BEFORE TRUNCATE ON encrypted_storage_pack_members FOR EACH STATEMENT
    EXECUTE FUNCTION reject_encrypted_pack_mutation();

COMMENT ON TABLE encrypted_storage_packs IS
    'DROP-U1n inactive candidate inventory. Never an entitlement or live placement; keep SINGLE.';
