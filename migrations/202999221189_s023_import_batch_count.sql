-- S023 / IMPORT-30MB: remove the logical 500-chapter ceiling. These
-- counters remain positive/nonnegative integers. Existing uniqueness,
-- chapter-number range, byte limits, fencing and all-or-nothing commit remain.
-- The old direct PACK stage count constraint is a physical transport limit;
-- jobs outside that envelope use SINGLE, not a smaller logical import.
ALTER TABLE chapter_import_batches
    DROP CONSTRAINT chapter_import_batches_chapter_count_check,
    ADD CONSTRAINT chapter_import_batches_chapter_count_check CHECK (chapter_count > 0);
ALTER TABLE chapter_import_jobs
    DROP CONSTRAINT chapter_import_jobs_expected_chapter_count_check,
    DROP CONSTRAINT chapter_import_jobs_saved_count_check,
    ADD CONSTRAINT chapter_import_jobs_expected_chapter_count_check CHECK (expected_chapter_count > 0),
    ADD CONSTRAINT chapter_import_jobs_saved_count_check CHECK (saved_count >= 0);
ALTER TABLE free_chapter_import_reservations
    DROP CONSTRAINT free_chapter_import_reservations_chapter_index_check,
    ADD CONSTRAINT free_chapter_import_reservations_chapter_index_check CHECK (chapter_index >= 0);
ALTER TABLE free_chapter_import_transports
    DROP CONSTRAINT free_chapter_import_transports_chapter_count_check,
    ADD CONSTRAINT free_chapter_import_transports_chapter_count_check CHECK (chapter_count > 0);

-- Only the internal structured manifest marker is added to the existing
-- canonical source contract. Legacy files and manifest roots stay <=700 KB.
ALTER TABLE chapter_import_jobs
    DROP CONSTRAINT chapter_import_jobs_source_filename_check,
    ADD CONSTRAINT chapter_import_jobs_source_filename_check
        CHECK (char_length(source_filename) BETWEEN 1 AND 128
           AND position('/' in source_filename)=0
           AND (right(lower(source_filename),4)='.txt'
                OR right(lower(source_filename),3)='.md'
                OR source_filename='selected.torimp')),
    ADD CONSTRAINT chapter_import_jobs_structured_manifest_size_check
        CHECK (source_filename<>'selected.torimp'
            OR (source_bytes BETWEEN 52 AND 1292 AND (source_bytes-12)%40=0)),
    ADD CONSTRAINT chapter_import_jobs_structured_namespace_check
        CHECK (source_filename<>'selected.torimp'
            OR source_key='staging/chapters/'||actor_user_id::text||'/'||
                book_id::text||'/'||command_key||'/selected');

-- Upload admission owns only immutable descriptors and receipts, never text.
-- A command tombstone is retained so a cancelled command cannot be revived.
-- At most one unfinished upload per actor and per book; expiry cleanup keeps
-- the slot until the fenced deletion has completed.
CREATE TABLE chapter_import_upload_sessions (
    actor_user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    book_id BIGINT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    command_key TEXT NOT NULL CHECK (command_key ~ '^[A-Za-z0-9_-]{43}$'),
    manifest BYTEA NOT NULL CHECK (
        octet_length(manifest) BETWEEN 52 AND 1292
        AND (octet_length(manifest)-12)%40=0),
    fingerprint BYTEA NOT NULL CHECK (octet_length(fingerprint)=32),
    reviewed_digest BYTEA NOT NULL CHECK (octet_length(reviewed_digest)=32),
    reviewed_revision BIGINT NOT NULL CHECK (reviewed_revision>=0),
    reviewed_highest INTEGER NOT NULL CHECK (reviewed_highest>=0),
    public_book BOOLEAN NOT NULL,
    reader_visible_book BOOLEAN NOT NULL CHECK (NOT reader_visible_book OR public_book),
    publish_now BOOLEAN NOT NULL CHECK (NOT publish_now OR public_book),
    verified_mask BIGINT NOT NULL DEFAULT 0 CHECK (verified_mask BETWEEN 0 AND 4294967295),
    phase TEXT NOT NULL DEFAULT 'open'
        CHECK (phase IN ('open','discarding','discarded','queued')),
    lease_epoch BIGINT NOT NULL DEFAULT 0 CHECK (lease_epoch>=0),
    lease_op SMALLINT CHECK (lease_op BETWEEN -2 AND 31),
    lease_until TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL DEFAULT (now()+INTERVAL '1 hour'),
    PRIMARY KEY (actor_user_id,command_key),
    CHECK ((lease_op IS NULL)=(lease_until IS NULL)),
    CHECK (phase NOT IN ('discarded','queued') OR lease_op IS NULL),
    CHECK (lease_op IS NULL OR (lease_op=-2)=(phase='discarding')),
    CHECK (expires_at>created_at AND expires_at<=created_at+INTERVAL '1 hour')
);
CREATE UNIQUE INDEX chapter_import_upload_one_actor
    ON chapter_import_upload_sessions(actor_user_id)
    WHERE phase IN ('open','discarding');
CREATE UNIQUE INDEX chapter_import_upload_one_book
    ON chapter_import_upload_sessions(book_id)
    WHERE phase IN ('open','discarding');
CREATE INDEX chapter_import_upload_expiry
    ON chapter_import_upload_sessions(expires_at,actor_user_id,command_key)
    WHERE phase IN ('open','discarding');
COMMENT ON TABLE chapter_import_upload_sessions IS
    'S023: immutable selected-record descriptors, verified receipts and upload/cleanup fences; never chapter plaintext.';


-- S023: one metadata projection for paging and the final reviewed-state seal.
-- No chapter text is returned. The last branch matches private queue readiness
-- (ready_announcements), without calculating dates or public preview windows.
CREATE FUNCTION tor_import_toc_rows(
    p_book bigint, p_actor bigint, p_after bigint, p_limit bigint
) RETURNS TABLE(number integer,title text,order_key bigint,state text)
LANGUAGE sql STABLE SECURITY INVOKER AS $$
    SELECT c.chapter_no,
           CASE WHEN c.is_deleted OR c.admin_hold OR c.author_draft_archived_at IS NOT NULL
                THEN NULL ELSE c.title END,
           COALESCE(c.display_order_key,c.chapter_no::bigint*4294967296),
           CASE WHEN c.is_deleted OR c.admin_hold OR c.author_draft_archived_at IS NOT NULL
                  THEN 'reserved'
                WHEN c.author_republication_pending OR c.reader_released_at>statement_timestamp()
                  OR EXISTS (SELECT 1 FROM chapter_scheduled_releases s
                      WHERE s.chapter_id=c.id AND s.book_id=c.book_id
                        AND s.owner_user_id=p_actor AND s.status IN ('pending','claimed')
                        AND c.visibility='draft' AND s.expected_revision=c.edit_revision
                        AND s.version_id=d.version_id) THEN 'delayed'
                WHEN b.registration_approval_decision_id IS NULL
                  AND (b.visibility='draft' OR b.visibility_status='pending_moderation')
                  AND (c.author_registration_release_pending
                       OR (c.visibility='public' AND p.chapter_id IS NOT NULL))
                  THEN 'awaiting_approval'
                WHEN c.visibility='public' AND p.chapter_id IS NOT NULL
                  THEN CASE WHEN b.visibility='public' AND b.visibility_status='active'
                            THEN 'published' ELSE 'unavailable' END
                WHEN c.visibility='draft' AND NOT c.author_registration_release_pending
                  AND p.version_id IS NULL
                  AND NOT EXISTS (SELECT 1 FROM chapter_scheduled_releases s
                                  WHERE s.chapter_id=c.id AND s.status IN ('pending','claimed'))
                  AND (CASE
                    WHEN c.access_level='free' AND c.price_amount=0 THEN EXISTS (
                        SELECT 1 FROM chapter_versions v WHERE v.chapter_id=c.id AND v.id=d.version_id)
                    WHEN c.access_level='paid' AND c.price_amount>0 THEN EXISTS (
                        SELECT 1 FROM chapter_versions v
                        JOIN storage_objects o ON o.id=v.storage_object_id
                        JOIN chapter_reader_manifests m ON m.chapter_id=c.id
                            AND m.version_id=v.id AND m.storage_object_id=o.id
                        WHERE v.chapter_id=c.id AND v.version_no=c.edit_revision
                          AND o.state='attached' AND o.object_kind='chapter'
                          AND o.verified_at IS NOT NULL)
                    ELSE false END)
                  THEN 'delayed'
                ELSE 'unavailable' END
    FROM books b JOIN chapters c ON c.book_id=b.id
    LEFT JOIN chapter_publications p ON p.chapter_id=c.id
    LEFT JOIN chapter_working_drafts d ON d.chapter_id=c.id
    WHERE b.id=p_book AND b.owner_user_id=p_actor
      AND COALESCE(c.display_order_key,c.chapter_no::bigint*4294967296)>p_after
    ORDER BY COALESCE(c.display_order_key,c.chapter_no::bigint*4294967296),c.id
    LIMIT p_limit
$$;

-- Fixed-width per-row digests bound aggregate memory independently of title
-- lengths. At most 32 bytes per occupied number, one ordered pass; this is
-- never evaluated once per chapter or per uploaded part.
-- Wire: domain UTF-8, book i64, SHA256(row) for each row in displayed order.
-- Row: number i32, key i64, state length i32 and UTF-8, title length i32
-- (-1 for reserved NULL), UTF-8 title if present. All integers big-endian.
CREATE FUNCTION tor_import_toc_digest(p_book bigint,p_actor bigint)
RETURNS bytea LANGUAGE sql STABLE SECURITY INVOKER AS $$
    SELECT sha256(convert_to('tor-import-toc-v1','UTF8') || int8send(p_book) ||
        COALESCE(string_agg(sha256(
            int4send(r.number) || int8send(r.order_key) ||
            int4send(octet_length(convert_to(r.state,'UTF8'))) || convert_to(r.state,'UTF8') ||
            int4send(COALESCE(octet_length(convert_to(r.title,'UTF8')),-1)) ||
            COALESCE(convert_to(r.title,'UTF8'),''::bytea)
        ),''::bytea ORDER BY r.order_key),''::bytea))
    FROM tor_import_toc_rows(p_book,p_actor,0,NULL) r
$$;
