-- ENOT #1467: authoring price preferences, not offers, ledger or grants.
-- Zero means no suggested paid price; NULL book value inherits its current owner.
-- Existing books inherit zero until an author explicitly configures a default.
CREATE TABLE author_chapter_price_defaults (
    user_id BIGINT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    price_minor BIGINT NOT NULL DEFAULT 0 CHECK (price_minor >= 0),
    revision BIGINT NOT NULL DEFAULT 0 CHECK (revision >= 0),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);
ALTER TABLE books
    ADD COLUMN chapter_price_override_minor BIGINT CHECK (chapter_price_override_minor >= 0),
    ADD COLUMN chapter_price_revision BIGINT NOT NULL DEFAULT 0 CHECK (chapter_price_revision >= 0);
