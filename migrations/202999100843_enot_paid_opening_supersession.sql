-- Mark obsolete private preparations without rewriting their identity or
-- adding a historical retention obligation to the comparison version.
ALTER TABLE book_paid_opening_preparations
    ADD COLUMN superseded_at TIMESTAMPTZ,
    ADD COLUMN superseded_by_paid_version_id BIGINT,
    ADD CONSTRAINT paid_opening_preparation_supersession_pair CHECK (
        (superseded_at IS NULL AND superseded_by_paid_version_id IS NULL)
        OR (
            superseded_at IS NOT NULL AND superseded_by_paid_version_id IS NOT NULL
            AND superseded_by_paid_version_id>0
            AND superseded_by_paid_version_id<>expected_paid_version_id
        )
    );
