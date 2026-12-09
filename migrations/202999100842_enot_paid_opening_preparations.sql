-- Reserve a future FREE version identity without creating a chapter version,
-- exposing bytes, or spending a slot budget. The expected paid version is a
-- compare-and-swap value, not a new historical pin. Its existing D-001 rights
-- and retention contracts are unchanged.
CREATE TABLE book_paid_opening_preparations (
    book_id BIGINT NOT NULL,
    policy_revision BIGINT NOT NULL,
    target_at TIMESTAMPTZ NOT NULL,
    chapter_id BIGINT NOT NULL REFERENCES chapters(id) ON DELETE CASCADE,
    expected_paid_version_id BIGINT NOT NULL CHECK (expected_paid_version_id>0),
    reserved_free_version_id BIGINT NOT NULL UNIQUE CHECK (reserved_free_version_id>0),
    reserved_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (book_id,policy_revision,target_at,chapter_id),
    FOREIGN KEY (book_id,policy_revision,target_at)
        REFERENCES book_paid_free_opening_slots(book_id,policy_revision,target_at)
        ON DELETE CASCADE,
    CHECK (expected_paid_version_id<>reserved_free_version_id)
);
