-- DROP-U1o: inert, revisioned physical source selection.
-- No live consumer, no backfill or activation. Original SINGLE is retained.
-- An absent row means generation 0 / canonical SINGLE. NULL pack_id means
-- SINGLE explicitly selected at a newer generation. Never infer entitlement.

CREATE TABLE encrypted_edition_placement_selection (
    chapter_id BIGINT NOT NULL,
    version_id BIGINT NOT NULL,
    object_id UUID NOT NULL REFERENCES storage_objects(id) ON DELETE RESTRICT,
    generation BIGINT NOT NULL CHECK (generation>0),
    pack_id UUID REFERENCES encrypted_storage_packs(id) ON DELETE RESTRICT,
    changed_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (chapter_id,version_id),
    CONSTRAINT encrypted_edition_placement_version_fk
        FOREIGN KEY (chapter_id,version_id)
        REFERENCES chapter_versions(chapter_id,id) ON DELETE RESTRICT
);
CREATE INDEX encrypted_edition_placement_pack_idx
    ON encrypted_edition_placement_selection(pack_id) WHERE pack_id IS NOT NULL;

CREATE FUNCTION guard_encrypted_edition_placement()
RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP='DELETE' THEN
        RAISE EXCEPTION 'encrypted placement selection cannot be deleted'
            USING ERRCODE='23514';
    END IF;
    IF TG_OP='INSERT' THEN
        IF NEW.generation<>1 OR NEW.pack_id IS NULL THEN
            RAISE EXCEPTION 'first encrypted placement must select PACK at generation 1'
                USING ERRCODE='23514';
        END IF;
    ELSIF ROW(NEW.chapter_id,NEW.version_id,NEW.object_id)
        IS DISTINCT FROM ROW(OLD.chapter_id,OLD.version_id,OLD.object_id)
        OR NEW.generation<>OLD.generation+1
        OR NEW.pack_id IS NOT DISTINCT FROM OLD.pack_id THEN
        RAISE EXCEPTION 'encrypted placement must advance by one and retain identity'
            USING ERRCODE='23514';
    END IF;
    IF NOT EXISTS (
        SELECT 1 FROM chapter_versions v
        JOIN storage_objects o ON o.id=v.storage_object_id
        JOIN chapter_encrypted_release_events r
          ON r.chapter_id=v.chapter_id AND r.version_id=v.id AND r.storage_object_id=o.id
        JOIN chapter_reader_manifests m
          ON m.chapter_id=v.chapter_id AND m.version_id=v.id
          AND m.storage_object_id=o.id AND m.content_sha256=v.content_sha256
        WHERE v.chapter_id=NEW.chapter_id AND v.id=NEW.version_id
          AND v.body_markdown IS NULL AND o.id=NEW.object_id
          AND o.state='attached' AND o.object_kind='chapter' AND o.codec='gzip'
          AND o.verified_at IS NOT NULL AND o.attached_at IS NOT NULL
          AND o.plaintext_sha256=v.content_sha256
          AND (NEW.pack_id IS NULL OR EXISTS (
              SELECT 1 FROM encrypted_storage_pack_members f
              JOIN encrypted_storage_packs p ON p.id=f.pack_id
              WHERE f.pack_id=NEW.pack_id AND f.chapter_id=v.chapter_id
                AND f.version_id=v.id AND f.object_id=o.id
                AND f.frame_bytes=o.size_bytes
                AND f.ciphertext_sha256=o.sha256_ciphertext AND p.bucket=o.bucket
          ))
    ) THEN
        RAISE EXCEPTION 'encrypted placement must match exact released object'
            USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END;
$$;
CREATE TRIGGER encrypted_edition_placement_guard
    BEFORE INSERT OR UPDATE OR DELETE ON encrypted_edition_placement_selection
    FOR EACH ROW EXECUTE FUNCTION guard_encrypted_edition_placement();
CREATE TRIGGER encrypted_edition_placement_no_truncate
    BEFORE TRUNCATE ON encrypted_edition_placement_selection
    FOR EACH STATEMENT EXECUTE FUNCTION reject_encrypted_pack_mutation();

COMMENT ON TABLE encrypted_edition_placement_selection IS
    'DROP-U1o inert selector: ordinary reader, signer, worker and GC do not consult it.';
