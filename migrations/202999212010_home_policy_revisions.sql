-- HOME-05F2: immutable nonfinancial home showcase policy revisions.
-- Reuse the live session/role boundary from editorial_administrator().
CREATE TABLE home_policy_revisions (
    revision bigint PRIMARY KEY CHECK (revision > 0),
    previous_revision bigint REFERENCES home_policy_revisions(revision),
    restored_from bigint REFERENCES home_policy_revisions(revision),
    actor_id bigint,
    command_key bytea,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    slots integer NOT NULL CHECK (slots BETWEEN 10 AND 40),
    editorial_limit integer NOT NULL CHECK (editorial_limit BETWEEN 0 AND 10),
    personalization_percent integer NOT NULL CHECK (
        personalization_percent BETWEEN 0 AND 100 AND personalization_percent % 5 = 0),
    owner_percent integer NOT NULL CHECK (
        owner_percent BETWEEN 10 AND 100 AND owner_percent % 5 = 0),
    minimum_organic_slots integer NOT NULL CHECK (minimum_organic_slots BETWEEN 0 AND slots),
    CHECK (editorial_limit <= (slots + 1) / 2),
    CHECK (editorial_limit <= slots - minimum_organic_slots),
    CHECK (
        (revision = 1 AND previous_revision IS NULL AND restored_from IS NULL
         AND actor_id IS NULL AND command_key IS NULL)
        OR
        (revision > 1 AND previous_revision IS NOT NULL AND previous_revision = revision - 1
         AND actor_id IS NOT NULL AND actor_id > 0
         AND command_key IS NOT NULL AND octet_length(command_key) = 32
         AND (restored_from IS NULL OR restored_from < previous_revision))
    ),
    UNIQUE (actor_id, command_key)
);

INSERT INTO home_policy_revisions
    (revision, slots, editorial_limit, personalization_percent, owner_percent, minimum_organic_slots)
VALUES (1, 40, 10, 80, 30, 30);

CREATE FUNCTION home_policy_revision_guard() RETURNS trigger
LANGUAGE plpgsql SET search_path=pg_catalog,public AS $$
DECLARE
    actor bigint;
    prior public.home_policy_revisions%ROWTYPE;
BEGIN
    actor := public.editorial_administrator();
    IF NEW.revision <= 1 OR NEW.actor_id IS DISTINCT FROM actor THEN
        RAISE EXCEPTION 'home policy administrator required' USING ERRCODE='42501';
    END IF;
    -- The predecessor FK and primary key enforce a contiguous append-only
    -- chain. Concurrent writes to the same successor cannot both commit.
    IF NEW.restored_from IS NOT NULL THEN
        SELECT * INTO prior FROM public.home_policy_revisions WHERE revision=NEW.restored_from;
        IF NOT FOUND OR
           ROW(NEW.slots,NEW.editorial_limit,NEW.personalization_percent,
               NEW.owner_percent,NEW.minimum_organic_slots)
           IS DISTINCT FROM
           ROW(prior.slots,prior.editorial_limit,prior.personalization_percent,
               prior.owner_percent,prior.minimum_organic_slots) THEN
            RAISE EXCEPTION 'home policy rollback must copy the historical settings'
                USING ERRCODE='23514';
        END IF;
    END IF;
    NEW.created_at := clock_timestamp();
    RETURN NEW;
END $$;

CREATE TRIGGER home_policy_revision_authority
    BEFORE INSERT ON home_policy_revisions
    FOR EACH ROW EXECUTE FUNCTION home_policy_revision_guard();
CREATE TRIGGER home_policy_revision_immutable
    BEFORE UPDATE OR DELETE ON home_policy_revisions
    FOR EACH ROW EXECUTE FUNCTION editorial_immutable_record();
CREATE TRIGGER home_policy_revision_no_truncate
    BEFORE TRUNCATE ON home_policy_revisions
    FOR EACH STATEMENT EXECUTE FUNCTION editorial_immutable_record();

COMMENT ON TABLE home_policy_revisions IS
    'Append-only administrative settings and receipts; no reader history or paid positions.';
