-- ENOT #1467: isolated policy storage, with no offer or payment behavior.
-- No row/zero on the account means off. NULL on the book inherits the account.
-- Zero on the book explicitly switches off the inherited preference.
ALTER TABLE author_chapter_price_defaults
    ADD COLUMN batch_discount_percent SMALLINT NOT NULL DEFAULT 0
        CHECK (batch_discount_percent BETWEEN 0 AND 99),
    ADD COLUMN batch_discount_revision BIGINT NOT NULL DEFAULT 0
        CHECK (batch_discount_revision >= 0);
ALTER TABLE books
    ADD COLUMN batch_discount_override_percent SMALLINT
        CHECK (batch_discount_override_percent BETWEEN 0 AND 99),
    ADD COLUMN batch_discount_revision BIGINT NOT NULL DEFAULT 0
        CHECK (batch_discount_revision >= 0);
