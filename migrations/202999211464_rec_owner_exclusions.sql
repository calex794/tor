-- HOME-05B2A: a reader excludes stable Book owner account IDs, not display names.
ALTER TABLE rec_topic_preferences
    ADD COLUMN excluded_owner_ids bigint[] NOT NULL DEFAULT '{}'::bigint[]
    CHECK (
        cardinality(excluded_owner_ids) <= 16
        AND array_position(excluded_owner_ids, NULL) IS NULL
        AND 0 < ALL(excluded_owner_ids)
    );
COMMENT ON COLUMN rec_topic_preferences.excluded_owner_ids IS
    'Explicit private choice; IDs stay stable across public handle/name changes.';
