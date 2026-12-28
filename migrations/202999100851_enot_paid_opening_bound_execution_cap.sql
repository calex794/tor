-- Bind configured caps to the exact persisted book/ownership/policy snapshot.
-- No data backfill, activation, policy enable, or revision inference.
ALTER TABLE book_paid_opening_authorizations
    ADD CONSTRAINT paid_opening_authorization_book_identity UNIQUE (book_id,id);

ALTER TABLE book_paid_opening_execution_caps
    ADD COLUMN authorization_id BIGINT,
    ADD CONSTRAINT paid_opening_cap_authorization_revision
        CHECK (authorization_id IS NULL OR authorization_id=policy_revision),
    ADD CONSTRAINT paid_opening_cap_exact_book_authorization
        FOREIGN KEY (book_id,authorization_id)
        REFERENCES book_paid_opening_authorizations (book_id,id)
        DEFERRABLE INITIALLY DEFERRED;
