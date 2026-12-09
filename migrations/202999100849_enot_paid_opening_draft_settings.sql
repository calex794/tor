-- Draft configuration only; neither table grants execution or activates work.
CREATE TABLE author_paid_opening_defaults (
    user_id BIGINT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    revision BIGINT NOT NULL CHECK (revision > 0),
    enabled BOOLEAN NOT NULL DEFAULT false,
    chapters_per_slot INTEGER NOT NULL CHECK (chapters_per_slot > 0),
    interval_days INTEGER NOT NULL CHECK (interval_days > 0),
    moscow_minute INTEGER NOT NULL CHECK (moscow_minute BETWEEN 0 AND 1439),
    configured_cap INTEGER NOT NULL CHECK (configured_cap >= -1)
);

CREATE TABLE book_paid_opening_settings (
    book_id BIGINT PRIMARY KEY REFERENCES books(id) ON DELETE CASCADE,
    -- Historical identity. Removing a user must not silently revive a setting.
    owner_user_id BIGINT NOT NULL CHECK (owner_user_id > 0),
    ownership_revision BIGINT NOT NULL CHECK (ownership_revision > 0),
    revision BIGINT NOT NULL CHECK (revision > 0),
    mode TEXT NOT NULL CHECK (mode IN ('off', 'inherit', 'override')),
    cadence_enabled BOOLEAN,
    chapters_per_slot INTEGER CHECK (chapters_per_slot > 0),
    interval_days INTEGER CHECK (interval_days > 0),
    moscow_minute INTEGER CHECK (moscow_minute BETWEEN 0 AND 1439),
    configured_cap INTEGER CHECK (configured_cap >= -1),
    CHECK (
        (mode = 'override' AND cadence_enabled IS NOT NULL AND chapters_per_slot IS NOT NULL
            AND interval_days IS NOT NULL AND moscow_minute IS NOT NULL AND configured_cap IS NOT NULL)
        OR (mode <> 'override' AND cadence_enabled IS NULL AND chapters_per_slot IS NULL
            AND interval_days IS NULL AND moscow_minute IS NULL AND configured_cap IS NULL)
    )
);
