-- Preserve the actual time an obsolete policy invalidates its slot, even
-- before the target. Completion time and policy invalidation are distinct.
ALTER TABLE book_paid_free_opening_slots
    ADD COLUMN policy_invalidated_at TIMESTAMPTZ,
    ADD CONSTRAINT paid_opening_slot_one_terminal_reason
        CHECK (closed_at IS NULL OR policy_invalidated_at IS NULL);

-- A policy revision cannot reopen the same occurrence with a fresh budget.
-- This ledger has no enabled scheduler or production writer.
CREATE UNIQUE INDEX book_paid_free_opening_slots_exact_occurrence
    ON book_paid_free_opening_slots (book_id,target_at);

DROP INDEX book_paid_free_opening_slots_due;
CREATE INDEX book_paid_free_opening_slots_due
    ON book_paid_free_opening_slots
    ((COALESCE(lease_expires_at,target_at)),target_at,book_id,policy_revision)
    WHERE closed_at IS NULL AND policy_invalidated_at IS NULL
      AND verified_chapters < planned_chapters;
