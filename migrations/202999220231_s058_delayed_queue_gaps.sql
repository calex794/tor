-- Relative number of unused slots before a waiting chapter. Zero is the
-- existing cadence. No independent absolute timer or release job is created.
ALTER TABLE chapters
    ADD COLUMN author_delayed_gap_slots integer NOT NULL DEFAULT 0,
    ADD CONSTRAINT chapters_delayed_gap_slots_check
        CHECK (author_delayed_gap_slots BETWEEN 0 AND 36500000);
