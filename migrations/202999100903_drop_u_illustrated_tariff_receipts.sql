-- DROP-U2c3c2: extend immutable same-edition receipts with complete image
-- identity. Existing text-only receipts keep the empty image set.
ALTER TABLE chapter_tariff_transition_receipts
    ADD COLUMN asset_snapshot JSONB NOT NULL DEFAULT '[]'::jsonb
    CHECK (jsonb_typeof(asset_snapshot)='array'
           AND jsonb_array_length(asset_snapshot)<=64);

-- No secrets, signed URLs, plaintext or entitlement. Return NULL, not a
-- partial array, if any attached membership is invalid. Ordering is stable.
CREATE FUNCTION chapter_tariff_asset_snapshot(chapter BIGINT, edition BIGINT)
RETURNS JSONB LANGUAGE sql STABLE AS $$
    SELECT CASE
        WHEN count(*)=0 THEN '[]'::jsonb
        WHEN count(*)<=64 AND bool_and(COALESCE(
            o.state='attached' AND o.object_kind='chapter_asset' AND o.codec='none'
            AND o.verified_at IS NOT NULL AND o.attached_at IS NOT NULL
            AND o.bucket=b.bucket AND o.size_bytes BETWEEN 32 AND 8388624
            AND o.plaintext_sha256<>decode(repeat('00',32),'hex')
            AND a.ordinal BETWEEN 1 AND 64
            AND a.media_type IN ('image/png','image/jpeg','image/webp')
            AND o.object_key='private/chapter-assets/' || o.id::text || '.enc'
            AND o.object_aad=convert_to(
                'tor.encrypted.asset.v1' || E'\n' ||
                a.chapter_id::text || E'\n' || a.version_id::text || E'\n' ||
                o.id::text || E'\n' || encode(o.plaintext_sha256,'hex') || E'\n',
                'UTF8'),false))
        THEN jsonb_agg(jsonb_build_object(
            'ordinal',a.ordinal,'object_id',a.storage_object_id::text,
            'media_type',a.media_type,'plaintext_sha256',encode(o.plaintext_sha256,'hex'),
            'ciphertext_sha256',encode(o.sha256_ciphertext,'hex'),
            'ciphertext_bytes',o.size_bytes,'nonce',encode(o.object_nonce,'hex'),
            'aad',encode(o.object_aad,'hex'),'kek_id',o.kek_id
        ) ORDER BY a.ordinal)
        ELSE NULL
    END
    FROM chapter_version_assets a
    JOIN chapter_versions v ON v.chapter_id=a.chapter_id AND v.id=a.version_id
    LEFT JOIN storage_objects b ON b.id=v.storage_object_id
    LEFT JOIN storage_objects o ON o.id=a.storage_object_id
    WHERE a.chapter_id=chapter AND a.version_id=edition;
$$;

-- Preserve every existing body, placement, owner and scheduled-slot guard.
CREATE OR REPLACE FUNCTION guard_chapter_tariff_transition_receipt()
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
          AND NEW.asset_snapshot=chapter_tariff_asset_snapshot(c.id,v.id)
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
