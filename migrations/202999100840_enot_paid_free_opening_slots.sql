-- #1467: durable paid-opening slot cursor. No row, trigger, enabled policy,
-- scheduler or publication is created by this additive migration.
CREATE TABLE book_paid_free_opening_slots (
    book_id BIGINT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    policy_revision BIGINT NOT NULL CHECK (policy_revision > 0),
    target_at TIMESTAMPTZ NOT NULL CHECK (extract(second FROM target_at)=0),
    planned_chapters INTEGER NOT NULL CHECK (planned_chapters > 0),
    verified_chapters INTEGER NOT NULL DEFAULT 0
        CHECK (verified_chapters >= 0 AND verified_chapters <= planned_chapters),
    claim_epoch BIGINT NOT NULL DEFAULT 0 CHECK (claim_epoch >= 0),
    lease_expires_at TIMESTAMPTZ CHECK (lease_expires_at > target_at),
    closed_at TIMESTAMPTZ CHECK (closed_at >= target_at),
    PRIMARY KEY (book_id,policy_revision,target_at),
    CHECK (lease_expires_at IS NULL OR claim_epoch > 0)
);

CREATE INDEX book_paid_free_opening_slots_due
    ON book_paid_free_opening_slots
    ((COALESCE(lease_expires_at,target_at)),target_at,book_id,policy_revision)
    WHERE closed_at IS NULL AND verified_chapters < planned_chapters;
