-- BOOK-CREATE-PERMISSION-01: no automatic grants, including existing users.
ALTER TABLE users ADD COLUMN can_create_books BOOLEAN NOT NULL DEFAULT FALSE;

CREATE TABLE account_book_creation_events (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id BIGINT NOT NULL REFERENCES users(id),
    changed_by BIGINT NOT NULL REFERENCES users(id),
    enabled BOOLEAN NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX account_book_creation_events_by_user
    ON account_book_creation_events(user_id, id DESC);
CREATE INDEX users_book_creation_lookup_name
    ON users(lower(display_name), id);
