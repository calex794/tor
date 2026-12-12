"""ALGO-06: isolated per-(slot,book) campaign winner projection.

Generation changes commit with the campaign mutation. An expired or dirty
key uses live winner lookup; a fresh key never touches the campaign table.
No user/session/book authorization fields are stored here.
"""
import json
import time

import arena

INSTALL = """
CREATE SCHEMA tor_algo06_cache;
REVOKE ALL ON SCHEMA tor_algo06_cache FROM PUBLIC;

-- Diagnostic-only index; benchmark A4 on the same physical schema too.
CREATE INDEX algo06_live_key_winner_idx
ON public.editorial_campaigns(slot,book_id,priority DESC,id)
WHERE status='active';

CREATE SEQUENCE tor_algo06_cache.generation_seq AS bigint;
CREATE TABLE tor_algo06_cache.epochs (
    slot text NOT NULL,
    book_id bigint NOT NULL,
    generation bigint NOT NULL CHECK(generation>0),
    PRIMARY KEY(slot,book_id)
);
CREATE TABLE tor_algo06_cache.snapshots (
    slot text NOT NULL,
    book_id bigint NOT NULL,
    generation bigint NOT NULL CHECK(generation>0),
    built_at timestamptz NOT NULL,
    valid_until timestamptz NOT NULL,
    id bigint,
    revision bigint,
    priority smallint,
    PRIMARY KEY(slot,book_id),
    CHECK(built_at<valid_until),
    CHECK((id IS NULL AND revision IS NULL AND priority IS NULL)
       OR (id IS NOT NULL AND revision IS NOT NULL AND priority IS NOT NULL))
);
-- Snapshot generation and mutation generation live in separate tables.
-- A stale builder cannot overwrite the mutation's generation.
CREATE FUNCTION tor_algo06_cache.touch(p_slot text,p_book bigint)
RETURNS void LANGUAGE sql SECURITY DEFINER SET search_path=pg_catalog AS $$
    INSERT INTO tor_algo06_cache.epochs(slot,book_id,generation)
    VALUES(p_slot,p_book,nextval('tor_algo06_cache.generation_seq'))
    ON CONFLICT(slot,book_id) DO UPDATE SET generation=excluded.generation
$$;
REVOKE ALL ON FUNCTION tor_algo06_cache.touch(text,bigint) FROM PUBLIC;

CREATE FUNCTION tor_algo06_cache.invalidate()
RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog AS $$
BEGIN
    IF TG_OP='TRUNCATE' THEN
        UPDATE tor_algo06_cache.epochs SET generation=nextval('tor_algo06_cache.generation_seq');
    ELSIF TG_OP='INSERT' THEN
        PERFORM tor_algo06_cache.touch(NEW.slot,NEW.book_id);
    ELSIF TG_OP='DELETE' THEN
        PERFORM tor_algo06_cache.touch(OLD.slot,OLD.book_id);
    ELSIF (OLD.slot,OLD.book_id)=(NEW.slot,NEW.book_id) THEN
        PERFORM tor_algo06_cache.touch(NEW.slot,NEW.book_id);
    ELSIF (OLD.slot,OLD.book_id)<(NEW.slot,NEW.book_id) THEN
        PERFORM tor_algo06_cache.touch(OLD.slot,OLD.book_id);
        PERFORM tor_algo06_cache.touch(NEW.slot,NEW.book_id);
    ELSE
        PERFORM tor_algo06_cache.touch(NEW.slot,NEW.book_id);
        PERFORM tor_algo06_cache.touch(OLD.slot,OLD.book_id);
    END IF;
    RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION tor_algo06_cache.invalidate() FROM PUBLIC;
CREATE TRIGGER algo06_dirty_rows
AFTER INSERT OR UPDATE OR DELETE ON public.editorial_campaigns
FOR EACH ROW EXECUTE FUNCTION tor_algo06_cache.invalidate();
CREATE TRIGGER algo06_dirty_truncate
AFTER TRUNCATE ON public.editorial_campaigns
FOR EACH STATEMENT EXECUTE FUNCTION tor_algo06_cache.invalidate();
INSERT INTO tor_algo06_cache.epochs(slot,book_id,generation)
SELECT slot,book_id,nextval('tor_algo06_cache.generation_seq')
FROM (SELECT DISTINCT slot,book_id FROM public.editorial_campaigns) keys;
GRANT USAGE ON SCHEMA tor_algo06_cache TO tor_app;
GRANT SELECT ON ALL TABLES IN SCHEMA tor_algo06_cache TO tor_app;
"""

# Include a sentinel for keys with no live campaign, including future-only
# keys and deleted campaigns. Future starts/ends make only that key expire.
DIRTY = """
SELECT e.slot,e.book_id,e.generation
FROM tor_algo06_cache.epochs e
LEFT JOIN tor_algo06_cache.snapshots s USING(slot,book_id)
WHERE NOT COALESCE(s.generation=e.generation
    AND s.built_at<=now() AND now()<s.valid_until,false)
"""
REFRESH_BEGIN = """BEGIN ISOLATION LEVEL REPEATABLE READ;
SET LOCAL statement_timeout='5s';
SET LOCAL lock_timeout='75ms';"""
REFRESH_LOCK = "SELECT pg_try_advisory_xact_lock(760406,1)"


def refresh_body(batch):
    arena.require(isinstance(batch,int) and 1<=batch<=20000,"invalid key batch")
    return f"""
WITH due AS MATERIALIZED (
    {DIRTY} ORDER BY e.slot,e.book_id LIMIT {batch}
), written AS (
    INSERT INTO tor_algo06_cache.snapshots(slot,book_id,generation,built_at,valid_until,id,revision,priority)
    SELECT e.slot,e.book_id,e.generation,now(),COALESCE(b.boundary,'infinity'::timestamptz),
           w.id,w.revision,w.priority
    FROM due e
    LEFT JOIN LATERAL (
        SELECT c.id,c.revision,c.priority FROM public.editorial_campaigns c
        WHERE c.slot=e.slot AND c.book_id=e.book_id AND c.status='active'
          AND c.starts_at<=now() AND c.ends_at>now()
        ORDER BY c.priority DESC,c.id LIMIT 1
    ) w ON true
    LEFT JOIN LATERAL (
        SELECT min(t.boundary) AS boundary
        FROM public.editorial_campaigns c
        CROSS JOIN LATERAL (VALUES(c.starts_at),(c.ends_at)) t(boundary)
        WHERE c.slot=e.slot AND c.book_id=e.book_id AND c.status='active'
          AND t.boundary>now()
    ) b ON true
    ON CONFLICT(slot,book_id) DO UPDATE SET
       generation=excluded.generation,built_at=excluded.built_at,
       valid_until=excluded.valid_until,id=excluded.id,
       revision=excluded.revision,priority=excluded.priority
    RETURNING 1
) SELECT count(*) FROM written;
"""


def install():
    arena.guard()
    arena.psql(INSTALL, "tor_ci")
    arena.psql("ANALYZE editorial_campaigns; ANALYZE tor_algo06_cache.epochs;", "tor_ci")


def dirty():
    return [tuple(line.split("|")) for line in arena.psql(DIRTY+" ORDER BY e.slot,e.book_id;").splitlines()]


def refresh(batch=128):
    arena.guard()
    started=time.monotonic()
    value=arena.psql(
        REFRESH_BEGIN+"\n"+REFRESH_LOCK+r""" AS owner \gset
\if :owner
"""+refresh_body(batch)+r"""
COMMIT;
\else
ROLLBACK;
\echo skipped
\endif
""", "tor_ci")
    arena.require(value=="skipped" or value.isdigit(),"unexpected refresh result")
    return {"rows":None if value=="skipped" else int(value),
            "ms":(time.monotonic()-started)*1000}



def retire(batch=128):
    """Prune keys with no active present/future campaign, never history.

    Same maintenance lock as refresh. Lock epochs first and recheck in a
    separate READ COMMITTED statement, so a concurrent activation cannot
    disappear. A blocked touch recreates the key after retirement commits.
    No uncommitted rows or half-deleted key/snapshot pairs reach readers.
    """
    arena.guard()
    arena.require(isinstance(batch,int) and 1<=batch<=512,"invalid retirement batch")
    started=time.monotonic()
    value=arena.psql(
        "BEGIN ISOLATION LEVEL READ COMMITTED;\n"
        "SET LOCAL statement_timeout='5s'; SET LOCAL lock_timeout='75ms';\n"
        + REFRESH_LOCK + r""" AS owner \gset
\if :owner
CREATE TEMP TABLE retire_keys(slot text,book_id bigint,PRIMARY KEY(slot,book_id)) ON COMMIT DROP;
""" + f"""
INSERT INTO retire_keys
SELECT e.slot,e.book_id FROM tor_algo06_cache.epochs e
WHERE NOT EXISTS (
    SELECT 1 FROM public.editorial_campaigns c
    WHERE c.slot=e.slot AND c.book_id=e.book_id
      AND c.status='active' AND c.ends_at>now()
)
ORDER BY e.slot,e.book_id LIMIT {batch}
FOR UPDATE OF e SKIP LOCKED;

-- Fresh statement snapshot after epoch locks. Keep future-only keys.
DELETE FROM retire_keys k WHERE EXISTS (
    SELECT 1 FROM public.editorial_campaigns c
    WHERE c.slot=k.slot AND c.book_id=k.book_id
      AND c.status='active' AND c.ends_at>now()
);
DELETE FROM tor_algo06_cache.snapshots s USING retire_keys k
WHERE (s.slot,s.book_id)=(k.slot,k.book_id);
WITH deleted AS (
    DELETE FROM tor_algo06_cache.epochs e USING retire_keys k
    WHERE (e.slot,e.book_id)=(k.slot,k.book_id)
    RETURNING 1
) SELECT count(*) FROM deleted;
""" + r"""
COMMIT;
\else
ROLLBACK;
\echo skipped
\endif
""", "tor_ci")
    arena.require(value=="skipped" or value.isdigit(),"unexpected retirement result")
    return {"rows":None if value=="skipped" else int(value),
            "ms":(time.monotonic()-started)*1000}


def initialize():
    # Bound each transaction; avoid building all keys in one write.
    reports=[]
    while True:
        r=refresh(512)
        reports.append(r)
        arena.require(r["rows"] is not None,"unexpected init writer contention")
        if r["rows"]==0:
            break
        arena.require(len(reports)<100,"initial projection not converging")
    arena.psql("ANALYZE tor_algo06_cache.snapshots;", "tor_ci")
    arena.require(not dirty(),"initial projection not fresh")
    return reports


def compare(slot="home_featured", user="NULL", digest="NULL", host="NULL"):
    args=f"{user},'{slot}',{host},{digest}"
    result=arena.psql(
        "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;\n"
        "SET LOCAL statement_timeout='750ms'; SET LOCAL lock_timeout='75ms';\n"
        + "\n".join(f"PREPARE {name}(bigint,text,bigint,bytea) AS {arena.QUERIES[name]};"
                    for name in ("a4","a6"))
        + f"\n\\echo A4\nEXECUTE a4({args});\n\\echo A6\nEXECUTE a6({args});\nCOMMIT;"
    ).splitlines()
    i,j=result.index("A4"),result.index("A6")
    arena.require(result[i+1:j]==result[j+1:],"A6 ordered result differs from A4")
    return result[j+1:]


def plan(slot="home_featured", expect_dirty=0):
    raw=arena.psql(
        "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;\n"
        "SET LOCAL statement_timeout='750ms'; SET LOCAL lock_timeout='75ms';\n"
        f"PREPARE a6(bigint,text,bigint,bytea) AS {arena.QUERIES['a6']};\n"
        f"EXPLAIN (ANALYZE,BUFFERS,FORMAT JSON,TIMING OFF) EXECUTE a6(NULL,'{slot}',NULL,NULL);\nCOMMIT;"
    )
    result=json.loads(raw)[0]
    def nodes(node):
        yield node
        for child in node.get("Plans",[]):
            yield from nodes(child)
    fallback=[p for p in nodes(result["Plan"]) if p.get("Relation Name")=="editorial_campaigns"]
    arena.require(fallback,"missing live fallback plan")
    arena.require(all(p.get("Actual Loops",0)<=expect_dirty for p in fallback),
                  "fallback executed for an unchanged key")
    if expect_dirty:
        arena.require(any(p.get("Actual Loops",0)>0 for p in fallback),
                      "dirty key did not execute live lookup")
    return result
