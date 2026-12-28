-- ENOT #1467: an author-owned cadence template, never a release setting.
CREATE TABLE author_delayed_publication_templates (
    user_id BIGINT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    interval_days INTEGER NOT NULL DEFAULT 1 CHECK (interval_days > 0),
    publication_times INTEGER[] NOT NULL DEFAULT ARRAY[540]
        CHECK (cardinality(publication_times) BETWEEN 1 AND 100
               AND array_position(publication_times, NULL) IS NULL
               AND 0 <= ALL(publication_times) AND 1439 >= ALL(publication_times)),
    revision BIGINT NOT NULL DEFAULT 0 CHECK (revision >= 0)
);
