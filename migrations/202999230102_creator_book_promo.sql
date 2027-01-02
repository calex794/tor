-- S020. Explicit creator shelf choices are separate from discovery consent,
-- public directed links and paid promotions.
CREATE TABLE book_creator_promo (
    book_id BIGINT PRIMARY KEY REFERENCES books(id) ON DELETE CASCADE,
    owner_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    revision BIGINT NOT NULL CHECK (revision>0),
    enabled BOOLEAN NOT NULL,
    mode TEXT NOT NULL CHECK (mode IN ('popular','new','random','pool'))
);
CREATE TABLE book_creator_promo_pool (
    book_id BIGINT NOT NULL REFERENCES book_creator_promo(book_id) ON DELETE CASCADE,
    target_id BIGINT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    PRIMARY KEY (book_id,target_id),
    CHECK (book_id<>target_id)
);
CREATE INDEX book_creator_promo_target ON book_creator_promo_pool(target_id);
