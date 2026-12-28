-- Durable identity and Moscow calendar anchor. This record never enables
-- a cap, grants eligibility, publishes a chapter, or resets a slot.
CREATE TABLE book_paid_opening_authorizations (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    book_id BIGINT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    owner_user_id BIGINT NOT NULL CHECK (owner_user_id > 0),
    ownership_revision BIGINT NOT NULL CHECK (ownership_revision > 0),
    selection_revision BIGINT NOT NULL CHECK (selection_revision > 0),
    account_revision BIGINT CHECK (account_revision > 0),
    anchor_day INTEGER NOT NULL CHECK (anchor_day BETWEEN 0 AND 2932896),
    UNIQUE NULLS NOT DISTINCT
        (book_id,owner_user_id,ownership_revision,selection_revision,account_revision)
);
