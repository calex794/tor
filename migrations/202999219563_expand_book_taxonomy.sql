-- META-IMPORT-04 / B: widen existing book taxonomy, preserve all rows and
-- the original NULL/empty protections. Do not edit historical migrations.
ALTER TABLE books
    DROP CONSTRAINT books_genres_check,
    DROP CONSTRAINT books_tags_check,
    DROP CONSTRAINT books_fandoms_check,
    ADD CONSTRAINT books_genres_check CHECK (
        cardinality(genres) <= 16
        AND array_position(genres, NULL) IS NULL
        AND array_position(genres, '') IS NULL
    ),
    ADD CONSTRAINT books_tags_check CHECK (
        cardinality(tags) <= 16
        AND array_position(tags, NULL) IS NULL
        AND array_position(tags, '') IS NULL
    ),
    ADD CONSTRAINT books_fandoms_check CHECK (
        cardinality(fandoms) <= 16
        AND array_position(fandoms, NULL) IS NULL
        AND array_position(fandoms, '') IS NULL
    );
