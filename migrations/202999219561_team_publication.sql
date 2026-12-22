-- D2-02/B/H/I: named public Team attribution is explicit, never a roster.
-- Existing teams and links remain private with respect to the new projection.
ALTER TABLE translation_teams
    ADD COLUMN public_profile_enabled BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE translation_team_books
    ADD COLUMN public_credit_owner_user_id BIGINT REFERENCES users(id) ON DELETE RESTRICT,
    ADD CONSTRAINT translation_team_public_credit_active
        CHECK (public_credit_owner_user_id IS NULL OR is_active);
CREATE INDEX translation_team_public_credit_owner
    ON translation_team_books(public_credit_owner_user_id,team_id,book_id)
    WHERE is_active AND public_credit_owner_user_id IS NOT NULL;
CREATE INDEX translation_team_public_credit_book
    ON translation_team_books(book_id) WHERE public_credit_owner_user_id IS NOT NULL;

-- Detach/re-attach or replacement provenance must never resurrect old consent.
CREATE FUNCTION tor_clear_team_link_public_credit() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    NEW.public_credit_owner_user_id := NULL;
    RETURN NEW;
END;
$$;
CREATE TRIGGER translation_team_link_public_credit_reset
    BEFORE UPDATE OF is_active,added_by_user_id ON translation_team_books
    FOR EACH ROW WHEN (OLD.is_active IS DISTINCT FROM NEW.is_active
                      OR OLD.added_by_user_id IS DISTINCT FROM NEW.added_by_user_id)
    EXECUTE FUNCTION tor_clear_team_link_public_credit();

-- Owner transfer invalidates consent even if an old owner later returns.
CREATE FUNCTION tor_clear_team_owner_public_credit() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    UPDATE translation_team_books SET public_credit_owner_user_id=NULL
    WHERE book_id=NEW.id AND public_credit_owner_user_id IS NOT NULL;
    RETURN NEW;
END;
$$;
CREATE TRIGGER book_transfer_public_team_credit_reset
    AFTER UPDATE OF owner_user_id ON books
    FOR EACH ROW WHEN (OLD.owner_user_id IS DISTINCT FROM NEW.owner_user_id)
    EXECUTE FUNCTION tor_clear_team_owner_public_credit();
