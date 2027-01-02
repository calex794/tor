-- ADMIN-REDESIGN #2207: additive reasons on the existing immutable audit.
-- Older decisions have no recorded reason; never fabricate one. Existing
-- BEFORE UPDATE OR DELETE guards and transaction ownership are unchanged.
ALTER TABLE moderation_book_hold_events
    ADD COLUMN reason TEXT
    CHECK (reason IS NULL OR (char_length(reason) BETWEEN 1 AND 2000
        AND btrim(reason) <> ''));

ALTER TABLE moderation_book_visibility_events
    ADD COLUMN reason TEXT
    CHECK (reason IS NULL OR (char_length(reason) BETWEEN 1 AND 2000
        AND btrim(reason) <> ''));
