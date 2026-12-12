"""Disposable PostgreSQL shared campaign winner cache; never a production migration."""
import json
import time
from pathlib import Path

import arena

INSTALL = """
CREATE SCHEMA tor_algo04_cache;
REVOKE ALL ON SCHEMA tor_algo04_cache FROM PUBLIC;
CREATE TABLE tor_algo04_cache.epoch (
    singleton boolean PRIMARY KEY CHECK (singleton),
    generation bigint NOT NULL CHECK (generation > 0)
);
INSERT INTO tor_algo04_cache.epoch VALUES (true,1);
CREATE TABLE tor_algo04_cache.state (
    singleton boolean PRIMARY KEY CHECK (singleton),
    generation bigint NOT NULL,
    built_at timestamptz NOT NULL,
    valid_until timestamptz NOT NULL,
    CHECK (built_at < valid_until)
);
CREATE TABLE tor_algo04_cache.candidates (
    slot text NOT NULL,
    book_id bigint NOT NULL,
    id bigint NOT NULL,
    revision bigint NOT NULL,
    priority smallint NOT NULL,
    PRIMARY KEY (slot,book_id)
);
CREATE FUNCTION tor_algo04_cache.invalidate() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog AS $$
BEGIN
    UPDATE tor_algo04_cache.epoch SET generation=generation+1 WHERE singleton;
    RETURN NULL;
END;
$$;
REVOKE ALL ON FUNCTION tor_algo04_cache.invalidate() FROM PUBLIC;
CREATE TRIGGER algo04_invalidate_rows
AFTER INSERT OR UPDATE OR DELETE ON public.editorial_campaigns
FOR EACH ROW EXECUTE FUNCTION tor_algo04_cache.invalidate();
CREATE TRIGGER algo04_invalidate_truncate
AFTER TRUNCATE ON public.editorial_campaigns
FOR EACH STATEMENT EXECUTE FUNCTION tor_algo04_cache.invalidate();
GRANT USAGE ON SCHEMA tor_algo04_cache TO tor_app;
GRANT SELECT ON ALL TABLES IN SCHEMA tor_algo04_cache TO tor_app;
"""

# Single refresh writer in this experiment. Every reader uses the same
# REPEATABLE READ snapshot for epoch, cached assignments and live authority.
# A concurrent change can make a freshly built cache stale, but not usable:
# the writer's old generation will differ from the committed generation.
# One background writer may rebuild across all processes. A competing writer
# skips instead of waiting. Keep the generation and data in one RR snapshot.
REFRESH_BEGIN = """BEGIN ISOLATION LEVEL REPEATABLE READ;
SET LOCAL statement_timeout='2s';
SET LOCAL lock_timeout='75ms';"""
REFRESH_LOCK = "SELECT pg_try_advisory_xact_lock(760404, 1)"
REFRESH_BODY = """
DELETE FROM tor_algo04_cache.candidates;
INSERT INTO tor_algo04_cache.candidates(slot,book_id,id,revision,priority)
SELECT DISTINCT ON (c.slot,c.book_id) c.slot,c.book_id,c.id,c.revision,c.priority
FROM public.editorial_campaigns c
WHERE c.status='active' AND c.starts_at<=now() AND c.ends_at>now()
ORDER BY c.slot,c.book_id,c.priority DESC,c.id;
DELETE FROM tor_algo04_cache.state;
INSERT INTO tor_algo04_cache.state
SELECT true,e.generation,now(),COALESCE((
    SELECT min(boundary)
    FROM public.editorial_campaigns c
    CROSS JOIN LATERAL (VALUES (c.starts_at),(c.ends_at)) t(boundary)
    WHERE c.status='active' AND boundary>now()
),'infinity'::timestamptz)
FROM tor_algo04_cache.epoch e WHERE e.singleton;
"""
REFRESH = REFRESH_BEGIN + "\n" + REFRESH_LOCK + r""" AS refresh_owner \gset
\if :refresh_owner
""" + REFRESH_BODY + r"""
COMMIT;
\echo REFRESH built
\else
ROLLBACK;
\echo REFRESH skipped
\endif
"""

HIT = """SELECT EXISTS (
    SELECT 1 FROM tor_algo04_cache.state s
    JOIN tor_algo04_cache.epoch e USING(singleton)
    WHERE s.generation=e.generation AND s.built_at<=now() AND now()<s.valid_until
)"""


# Polling checks do not rewrite valid rows. Recheck the epoch and next
# boundary only after winning the advisory lock, in the same RR snapshot.
# Force-refresh remains a diagnostic-only primitive for explicit races.
DUE_REFRESH = REFRESH_BEGIN + "\n" + REFRESH_LOCK + r""" AS refresh_owner \gset
\if :refresh_owner
""" + HIT + r""" AS cache_current \gset
\if :cache_current
ROLLBACK;
\echo REFRESH current
\else
""" + REFRESH_BODY + r"""
COMMIT;
\echo REFRESH built
\endif
\else
ROLLBACK;
\echo REFRESH skipped
\endif
"""


def try_refresh_if_due():
    arena.guard()
    start = time.monotonic()
    outcome = arena.psql(DUE_REFRESH, "tor_ci")
    arena.require(outcome in ("REFRESH built", "REFRESH skipped", "REFRESH current"),
                  "missing due refresh outcome")
    return {"outcome": outcome.split()[-1], "ms": (time.monotonic()-start)*1000}


def install():
    arena.guard()
    arena.psql(INSTALL, "tor_ci")


def try_refresh():
    arena.guard()
    start = time.monotonic()
    outcome = arena.psql(REFRESH, "tor_ci")
    arena.require(outcome in ("REFRESH built", "REFRESH skipped"), "missing refresh outcome")
    return {"outcome": outcome.split()[-1], "ms": (time.monotonic()-start)*1000}


def refresh():
    report = try_refresh()
    arena.require(report["outcome"] == "built", "expected sole refresh writer")
    arena.psql("ANALYZE tor_algo04_cache.candidates;", "tor_ci")
    return report["ms"]


def compare(expect_hit, role="guest", slot="home_featured", user="NULL", digest="NULL"):
    # Compare exact A4, original A5 and the real split branch in one snapshot.
    args = f"{user},'{slot}',NULL,{digest}"
    result = arena.psql(
        "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;\n"
        "SET LOCAL statement_timeout='750ms'; SET LOCAL lock_timeout='75ms';\n"
        + HIT + " AS cache_hit \\gset\n\\echo :cache_hit\n"
        + "\n".join(f"PREPARE {name}(bigint,text,bigint,bytea) AS {arena.QUERIES[name]};"
                    for name in ("a4","a5","a5b"))
        + f"\n\\echo A4\nEXECUTE a4({args});\n\\echo A5\nEXECUTE a5({args});"
        + f"\n\\echo A5B\n\\if :cache_hit\nEXECUTE a5b({args});\n\\else\nEXECUTE a4({args});\n\\endif\nCOMMIT;"
    ).splitlines()
    arena.require(result[0] == ("t" if expect_hit else "f"), f"unexpected cache validity: {role}")
    idx4, idx5, idxb = (result.index(label) for label in ("A4","A5","A5B"))
    rows4, rows5, rowsb = result[idx4+1:idx5], result[idx5+1:idxb], result[idxb+1:]
    arena.require(rows4 == rows5 == rowsb, f"A4/A5/A5B changed-state mismatch: {role}")
    return rowsb


def assert_hit_plan():
    raw = arena.psql(
        "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;\n"
        "SET LOCAL statement_timeout='750ms'; SET LOCAL lock_timeout='75ms';\n"
        f"PREPARE a5(bigint,text,bigint,bytea) AS {arena.QUERIES['a5']};\n"
        "EXPLAIN (ANALYZE,BUFFERS,FORMAT JSON,TIMING OFF) EXECUTE a5(NULL,'home_promo_strip',NULL,NULL);\nCOMMIT;"
    )
    plan = json.loads(raw)[0]
    def nodes(node):
        yield node
        for child in node.get("Plans", []):
            yield from nodes(child)
    fallback = [n for n in nodes(plan["Plan"]) if n.get("Relation Name") == "editorial_campaigns"]
    arena.require(fallback and all(n.get("Actual Loops", -1)==0 for n in fallback),
                  "warm cache still scans editorial_campaigns")
    return plan


def split_plans():
    # Compare the real generic/custom shapes on the same warm fixture.
    plans = {}
    for mode in ("force_custom_plan", "force_generic_plan"):
        for name in ("a4", "a5", "a5b"):
            raw = arena.psql(
                "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;\n"
                "SET LOCAL statement_timeout='750ms'; SET LOCAL lock_timeout='75ms';\n"
                f"SET LOCAL plan_cache_mode='{mode}';\n"
                f"PREPARE {name}(bigint,text,bigint,bytea) AS {arena.QUERIES[name]};\n"
                f"EXPLAIN (ANALYZE,BUFFERS,FORMAT JSON,TIMING OFF) EXECUTE {name}(NULL,'home_promo_strip',NULL,NULL);\nCOMMIT;"
            )
            plan = json.loads(raw)[0]
            if name == "a5b":
                def nodes(node):
                    yield node
                    for child in node.get("Plans", []):
                        yield from nodes(child)
                arena.require(not any(n.get("Relation Name") == "editorial_campaigns"
                                      for n in nodes(plan["Plan"])),
                              "split warm plan touches live campaign table")
            plans[f"{mode}-{name}"] = plan
    return plans


def admin_write(sql, rollback=False):
    arena.psql("BEGIN; SELECT set_config('tor.editorial_session',repeat('11',32),true);\n"
               + sql + (";\nROLLBACK;" if rollback else ";\nCOMMIT;"))


def wait_boundary(ident, field):
    arena.require(field in ("starts_at","ends_at"), "invalid time field")
    deadline = time.monotonic()+35
    while time.monotonic()<deadline:
        if arena.psql(f"SELECT now()>={field} FROM editorial_campaigns WHERE id={ident};") == "t":
            return
        time.sleep(0.2)
    raise RuntimeError("scheduled boundary did not arrive")


def mutation_checks(users):
    install()
    # Empty/unbuilt cache: exact live fallback.
    initial = compare(False)
    arena.require(len(initial)==2, "unexpected small fixture")
    refresh()
    arena.require(compare(True)==initial, "warm cache mismatch")
    assert_hit_plan()
    winner, _, book, _ = initial[0].split("|")
    # Book visibility changes do not require refreshing campaign metadata.
    arena.psql(f"UPDATE books SET admin_hold=true WHERE id={int(book)};")
    arena.require(all(r.split("|")[2]!=book for r in compare(True)), "hidden book leaked")
    arena.psql(f"UPDATE books SET admin_hold=false WHERE id={int(book)};")
    # Session revocation remains a live check, with no campaign invalidation.
    uid = int(users["member"])
    digest = "decode(repeat('22',32),'hex')"
    arena.require(compare(True,"member",user=uid,digest=digest), "member has no cards")
    arena.psql(f"UPDATE sessions SET revoked_at=now() WHERE user_id={uid};", "tor_ci")
    arena.require(compare(True,"revoked",user=uid,digest=digest)==[], "revoked session leaked")
    # Rolled-back writes must not invalidate committed state.
    pause = f"UPDATE editorial_campaigns SET status='paused',revision=revision+1,updated_at=clock_timestamp() WHERE id={int(winner)}"
    admin_write(pause, rollback=True)
    arena.require(compare(True)==initial, "rollback changed cache or result")
    # Committed change must invalidate cache atomically, retaining exact fallback.
    admin_write(pause)
    changed = compare(False)
    arena.require(all(r.split("|")[0]!=winner for r in changed), "paused winner leaked")
    refresh()
    arena.require(compare(True)==changed, "refresh did not preserve new winner")
    # Actual time transitions with no write at the boundary.
    new_id = int(arena.psql("""BEGIN;
SELECT set_config('tor.editorial_session',repeat('11',32),true);
INSERT INTO editorial_campaigns(book_id,slot,status,starts_at,ends_at,priority,revision,created_by)
SELECT b.id,'home_featured','active',now()+interval '8 seconds',now()+interval '16 seconds',
       100,2,u.id FROM books b,users u
WHERE b.source_identity='ci:algo:12' AND u.email_normalized='algo-admin@example.invalid'
RETURNING id;
COMMIT;""").splitlines()[-1])
    compare(False)
    refresh()
    arena.require(all(r.split("|")[0]!=str(new_id) for r in compare(True)), "future campaign leaked")
    wait_boundary(new_id,"starts_at")
    arena.require(any(r.split("|")[0]==str(new_id) for r in compare(False)), "scheduled start lost")
    refresh()
    arena.require(any(r.split("|")[0]==str(new_id) for r in compare(True)), "started campaign missing")
    wait_boundary(new_id,"ends_at")
    arena.require(all(r.split("|")[0]!=str(new_id) for r in compare(False)), "expired campaign leaked")
    refresh()
    arena.require(all(r.split("|")[0]!=str(new_id) for r in compare(True)), "expired campaign cached")
    return {"unbuilt_fallback":True,"cache_hit_no_campaign_scan":True,
            "live_book_visibility":True,"live_session_revocation":True,
            "rollback":True,"committed_pause":True,"refresh":True,
            "scheduled_start":True,"scheduled_expiry":True}
