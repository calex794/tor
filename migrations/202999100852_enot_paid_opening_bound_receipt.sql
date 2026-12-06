-- Distinguish exact proof of bound execution from isolated unbound kernel
-- witnesses. No existing receipt acquires policy authority by backfill.
ALTER TABLE book_paid_opening_transition_receipts
    ADD COLUMN authorization_id BIGINT
        REFERENCES book_paid_opening_authorizations(id)
        DEFERRABLE INITIALLY DEFERRED;
