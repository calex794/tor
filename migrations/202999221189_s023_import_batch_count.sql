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
