-- TEAM-02A / S026: one namespace for canonical and historical Team URLs.
-- Keep numeric Team IDs and all existing publication/Book ACL rules unchanged.
CREATE FUNCTION tor_team_slug_valid(value text) RETURNS boolean
LANGUAGE sql IMMUTABLE STRICT AS $$
    SELECT char_length(value) BETWEEN 1 AND 64
       AND value COLLATE "C" ~ '^[a-z0-9]+(-[a-z0-9]+)*$'
       AND value COLLATE "C" ~ '[a-z]'
       AND value NOT IN ('admin','analytics','api','applications','books','catalog',
                         'create','invites','me','members','new','search','settings',
                         'statistics')
$$;

CREATE TABLE translation_team_slugs (
    slug text PRIMARY KEY CHECK (tor_team_slug_valid(slug)),
    team_id bigint REFERENCES translation_teams(id) ON DELETE SET NULL,
    is_current boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL DEFAULT now(),
    CHECK (team_id IS NOT NULL OR NOT is_current)
);
CREATE UNIQUE INDEX translation_team_slugs_one_current
    ON translation_team_slugs(team_id) WHERE is_current;
CREATE INDEX translation_team_slugs_team
    ON translation_team_slugs(team_id);

-- Explicit Russian transliteration does not depend on database locale or an
-- optional unaccent extension. Names containing no supported letters receive
-- a safe fallback; a collision never takes an existing or historic address.
CREATE FUNCTION tor_team_slug_base(team_name text) RETURNS text
LANGUAGE plpgsql IMMUTABLE STRICT AS $$
DECLARE
    letters text[] := ARRAY['а','б','в','г','д','е','ё','ж','з','и','й','к','л',
        'м','н','о','п','р','с','т','у','ф','х','ц','ч','ш','щ','ъ','ы','ь','э','ю','я'];
    latin text[] := ARRAY['a','b','v','g','d','e','yo','zh','z','i','y','k','l',
        'm','n','o','p','r','s','t','u','f','kh','ts','ch','sh','shch','','y','','e','yu','ya'];
    normalized text;
    i integer;
BEGIN
    normalized := lower(translate(team_name,
        'АБВГДЕЁЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯ',
        'абвгдеёжзийклмнопрстуфхцчшщъыьэюя') COLLATE "C");
    FOR i IN 1..array_length(letters, 1) LOOP
        normalized := replace(normalized, letters[i], latin[i]);
    END LOOP;
    normalized := trim(both '-' FROM
        regexp_replace(normalized COLLATE "C", '[^a-z0-9]+', '-', 'g'));
    normalized := rtrim(left(normalized, 64), '-');
    IF normalized = '' THEN
        RETURN 'team';
    END IF;
    IF NOT tor_team_slug_valid(normalized) THEN
        normalized := rtrim(left('team-' || normalized, 64), '-');
    END IF;
    RETURN normalized;
END;
$$;

CREATE FUNCTION tor_team_allocate_slug(p_team_id bigint, p_name text) RETURNS void
LANGUAGE plpgsql AS $$
DECLARE
    base text := tor_team_slug_base(p_name);
    candidate text;
    attempt integer;
BEGIN
    FOR attempt IN 0..31 LOOP
        candidate := CASE WHEN attempt = 0 THEN base ELSE
            rtrim(left(base, 53), '-') || '-' ||
            left(md5(p_team_id::text || ':' || attempt::text), 10) END;
        INSERT INTO translation_team_slugs(slug, team_id)
        VALUES(candidate, p_team_id) ON CONFLICT (slug) DO NOTHING;
        IF FOUND THEN
            RETURN;
        END IF;
    END LOOP;
    RAISE EXCEPTION 'could not allocate unique Team slug'
        USING ERRCODE = '23505';
END;
$$;

CREATE FUNCTION tor_team_create_slug() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    PERFORM tor_team_allocate_slug(NEW.id, NEW.name);
    RETURN NEW;
END;
$$;
CREATE TRIGGER translation_team_slug_on_create
    AFTER INSERT ON translation_teams FOR EACH ROW
    EXECUTE FUNCTION tor_team_create_slug();

-- Preserve reservations even if an existing fixture/administrative data
-- cleanup deletes a Team. This adds no user-facing deletion operation.
CREATE FUNCTION tor_team_retire_slugs() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    UPDATE translation_team_slugs SET is_current=false WHERE team_id=OLD.id;
    RETURN OLD;
END;
$$;
CREATE TRIGGER translation_team_slug_on_delete
    BEFORE DELETE ON translation_teams FOR EACH ROW
    EXECUTE FUNCTION tor_team_retire_slugs();

-- Deterministic backfill; leave names, ownership and existing consent intact.
DO $$
DECLARE
    existing record;
BEGIN
    FOR existing IN SELECT id, name FROM translation_teams ORDER BY id LOOP
        PERFORM tor_team_allocate_slug(existing.id, existing.name);
    END LOOP;
END;
$$;
