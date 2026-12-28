-- Dormant, revision-bound cap for the exact opening transaction. No configured
-- rows, account policy, scheduling change, worker activation or route.
CREATE TABLE book_paid_opening_execution_caps (
    book_id BIGINT PRIMARY KEY REFERENCES books(id) ON DELETE CASCADE,
    policy_revision BIGINT NOT NULL CHECK (policy_revision > 0),
    enabled BOOLEAN NOT NULL DEFAULT FALSE,
    remaining_openings INTEGER NOT NULL DEFAULT 0 CHECK (remaining_openings >= -1)
);
