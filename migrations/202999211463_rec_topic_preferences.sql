-- HOME-05B1: explicitly chosen, account-owned topics; no inferred history.
CREATE TABLE rec_topic_preferences (
    user_id bigint PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    revision bigint NOT NULL CHECK (revision > 0),
    preferred_genres text[] NOT NULL DEFAULT '{}'::text[] CHECK (
        cardinality(preferred_genres) <= 16
        AND array_position(preferred_genres, NULL) IS NULL
        AND array_position(preferred_genres, '') IS NULL
        AND octet_length(array_to_string(preferred_genres, '')) <= 1536
    ),
    preferred_tags text[] NOT NULL DEFAULT '{}'::text[] CHECK (
        cardinality(preferred_tags) <= 16
        AND array_position(preferred_tags, NULL) IS NULL
        AND array_position(preferred_tags, '') IS NULL
        AND octet_length(array_to_string(preferred_tags, '')) <= 1536
    ),
    preferred_fandoms text[] NOT NULL DEFAULT '{}'::text[] CHECK (
        cardinality(preferred_fandoms) <= 16
        AND array_position(preferred_fandoms, NULL) IS NULL
        AND array_position(preferred_fandoms, '') IS NULL
        AND octet_length(array_to_string(preferred_fandoms, '')) <= 1536
    ),
    excluded_genres text[] NOT NULL DEFAULT '{}'::text[] CHECK (
        cardinality(excluded_genres) <= 16
        AND array_position(excluded_genres, NULL) IS NULL
        AND array_position(excluded_genres, '') IS NULL
        AND octet_length(array_to_string(excluded_genres, '')) <= 1536
    ),
    excluded_tags text[] NOT NULL DEFAULT '{}'::text[] CHECK (
        cardinality(excluded_tags) <= 16
        AND array_position(excluded_tags, NULL) IS NULL
        AND array_position(excluded_tags, '') IS NULL
        AND octet_length(array_to_string(excluded_tags, '')) <= 1536
    ),
    excluded_fandoms text[] NOT NULL DEFAULT '{}'::text[] CHECK (
        cardinality(excluded_fandoms) <= 16
        AND array_position(excluded_fandoms, NULL) IS NULL
        AND array_position(excluded_fandoms, '') IS NULL
        AND octet_length(array_to_string(excluded_fandoms, '')) <= 1536
    ),
    CHECK (NOT (preferred_genres && excluded_genres)),
    CHECK (NOT (preferred_tags && excluded_tags)),
    CHECK (NOT (preferred_fandoms && excluded_fandoms))
);
COMMENT ON TABLE rec_topic_preferences IS
    'F-owned explicit account settings, independent of analytics consent.';
