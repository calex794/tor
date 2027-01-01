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
            OR (source_bytes BETWEEN 52 AND 1292 AND (source_bytes-12)%40=0));
