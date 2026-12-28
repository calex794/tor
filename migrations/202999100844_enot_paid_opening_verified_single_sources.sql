-- Verified private text staging, not a released FREE storage record.
-- The canonical key is derived from the exact chapter and reserved version.
CREATE TABLE book_paid_opening_verified_single_sources (
    reserved_free_version_id BIGINT PRIMARY KEY
        REFERENCES book_paid_opening_preparations(reserved_free_version_id) ON DELETE RESTRICT,
    bucket TEXT NOT NULL CHECK (
        bucket ~ '^[a-z][a-z0-9-]{1,61}[a-z0-9]$' AND bucket NOT LIKE 'public%'
    ),
    content_sha256 BYTEA NOT NULL CHECK (octet_length(content_sha256)=32),
    size_bytes BIGINT NOT NULL CHECK (size_bytes BETWEEN 1 AND 200000),
    verified_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);

CREATE TRIGGER opening_verified_single_source_immutable
    BEFORE UPDATE OR DELETE ON book_paid_opening_verified_single_sources
    FOR EACH ROW EXECUTE FUNCTION reject_free_chapter_storage_change();
