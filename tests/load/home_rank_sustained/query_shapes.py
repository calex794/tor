"""Paired exact-query parity and repeated prepared-plan measurements, PG18 CI only."""
import json
import os
from pathlib import Path
import re
import statistics
import subprocess
import sys

out = Path(sys.argv[1]).resolve() / "query-shapes"
out.mkdir()
scale = int(sys.argv[2])
assert scale in (100000, 1000000)
assert re.fullmatch(r"[A-Za-z0-9_./-]+", str(out))
url = os.environ["TEST_DATABASE_URL"]
assert os.environ["GITHUB_ACTIONS"] == "true"
assert os.environ["GITHUB_EVENT_NAME"] == "pull_request"
assert os.environ["GITHUB_REPOSITORY"] == "calex794/tor"
assert os.environ["GITHUB_HEAD_REF"] == "i/tor-home-query-shapes-01"
assert url == "postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci"
cmd = ["psql", "-X", "-qAt", "-F", "\t", "-v", "ON_ERROR_STOP=1", url]


def query(sql):
    return subprocess.check_output(cmd, input=sql, text=True, timeout=30).strip()


def replace_once(sql, old, new):
    assert sql.count(old) == 1, old
    return sql.replace(old, new, 1)


assert query("SELECT current_database(),current_user;") == "tor_ci\ttor_app"
actor1 = int(query("SELECT id FROM users WHERE email_normalized='home-load-reader-1@example.invalid';"))
actor2 = int(query("SELECT id FROM users WHERE email_normalized='home-load-reader-2@example.invalid';"))
missing_actor = int(query("SELECT max(id)+1 FROM users;"))
# The split-top-k variant relies on unique account and preference keys.
# Fixture verification is not a substitute for production schema acceptance.
assert query("SELECT count(*)=count(DISTINCT user_id) FROM rec_preference_accounts;") == "t"
assert query("SELECT count(*)=count(DISTINCT (user_id,book_id)) FROM rec_book_preferences;") == "t"

root = Path("crates")
hydrate = (root / "ads/src/repositories/editorial/home_rank/hydrate.sql").read_text().strip()
feedback = root / "recommendations/src/repositories/feedback"
discovery = (feedback / "discovery.rs").read_text()
serving = (feedback / "serving.rs").read_text()
cte_match = re.search(r'ACTOR_DISCOVERY_CTE: &str = r#"(.*?)"#;', discovery, re.S)
assert cte_match
cte = cte_match[1].strip()
start = serving.index("// The actor is used only for current discovery rights")
matches = re.findall(r'"\{ACTOR_DISCOVERY_CTE\}(.*?)"\s*\)', serving[start:], re.S)
assert len(matches) == 1
rec = cte + "\n" + matches[0].strip()

# H02: drive lookups by the actual bounded ID set without changing visibility.
tail = "FROM visible b LEFT JOIN live_campaigns c ON c.book_id=b.id\nWHERE b.id=ANY($3::bigint[])"
driver = """FROM (SELECT DISTINCT unnest($3::bigint[]) AS id) requested
CROSS JOIN LATERAL (
    SELECT v.* FROM visible v WHERE v.id=requested.id OFFSET 0
) b"""
hydrate_ids = replace_once(hydrate, tail, driver + "\nLEFT JOIN live_campaigns c ON c.book_id=b.id")
campaigns = re.search(r"live_campaigns AS MATERIALIZED \(\s*(SELECT DISTINCT ON\(c.book_id\).*?)\s*\)\s*SELECT b.id AS book_id", hydrate, re.S)
assert campaigns
winner = replace_once(campaigns[1], "SELECT DISTINCT ON(c.book_id)", "SELECT")
winner = replace_once(winner, "AND c.book_id=ANY($3::bigint[])", "AND c.book_id=b.id")
winner = replace_once(winner, "ORDER BY c.book_id,c.priority DESC,c.id", "ORDER BY c.priority DESC,c.id LIMIT 1")
hydrate_winner = replace_once(hydrate, tail, driver + "\nLEFT JOIN LATERAL (\n" + winner + "\n) c ON true")

# H03: keep exactly the same ACL, feedback revision, ordering and seed exclusion.
join = "LEFT JOIN rec_book_preferences f ON f.user_id=p.user_id AND f.book_id=b.id"
rec_lateral = replace_once(rec, join, """LEFT JOIN LATERAL (
    SELECT fp.* FROM rec_book_preferences fp
    WHERE fp.user_id=p.user_id AND fp.book_id=b.id OFFSET 0
) f ON true""")
rec_top = cte + """,
top_books AS MATERIALIZED (
    SELECT b.id,b.title,b.created_at
    FROM rec_actor_books b
    WHERE ($2::bigint IS NULL OR b.id<>$2)
      AND NOT EXISTS (
          SELECT 1 FROM rec_preference_accounts p
          JOIN rec_book_preferences f ON f.user_id=p.user_id
          WHERE p.user_id=$1 AND f.book_id=b.id
            AND (NOT(COALESCE(f.hidden,false) AND f.expires_at>now())) IS NOT TRUE
          OFFSET 0
      )
    ORDER BY b.created_at DESC,b.id DESC LIMIT $3
)
SELECT b.id,b.title,
       (COALESCE(p.feedback_epoch,0)*$4+COALESCE(f.revision,0)) AS revision
FROM top_books b
LEFT JOIN rec_preference_accounts p ON p.user_id=$1
LEFT JOIN rec_book_preferences f ON f.user_id=p.user_id AND f.book_id=b.id
ORDER BY b.created_at DESC,b.id DESC
"""

families = {
    "hydrate": ("bigint,bytea,bigint[]", {
        "original": hydrate, "ids_lateral": hydrate_ids, "ids_winner": hydrate_winner,
    }),
    "rec": ("bigint,bigint,bigint,bigint", {
        "original": rec, "preference_lateral": rec_lateral, "top_then_revision": rec_top,
    }),
}
for family, (_, variants) in families.items():
    for name, sql in variants.items():
        (out / f"{family}-{name}.sql").write_text(sql + "\n")


def array_sql(ids):
    return "ARRAY[" + ",".join(map(str, ids)) + "]::bigint[]"


ids = list(range(4001, 4257)) + list(range(scale - 255, scale + 1))
assert len(ids) == 512
digest1 = "sha256(convert_to(lpad('1',43,'0'),'UTF8'))"
digest2 = "sha256(convert_to(lpad('2',43,'0'),'UTF8'))"
hydrate_cases = {
    "guest": ("NULL,NULL," + array_sql(ids), None),
    "member1": (f"{actor1},{digest1}," + array_sql(ids), None),
    "member2": (f"{actor2},{digest2}," + array_sql(ids), None),
    "revoked_or_wrong_digest": (f"{actor1},{digest2}," + array_sql(ids), 0),
    "empty": (f"{actor1},{digest1},ARRAY[]::bigint[]", 0),
    "duplicates_and_absent": (f"{actor1},{digest1}," + array_sql([4001, 4051, 4051, 4052, scale + 1, scale + 2]), 1),
}
latest = int(query("SELECT id FROM books WHERE visibility='public' AND NOT admin_hold AND NOT is_deleted ORDER BY created_at DESC,id DESC LIMIT 1;"))
rec_cases = {
    "guest": ("NULL,NULL,10,1000000000", 10),
    "member1_hidden_newest": (f"{actor1},NULL,10,1000000000", 10),
    "member2": (f"{actor2},NULL,10,1000000000", 10),
    "member1_seed": (f"{actor1},{latest},20,1000000000", 20),
    "unknown_actor": (f"{missing_actor},NULL,10,1000000000", 0),
}
# Validate that the intended Hide fixture is actually present.
assert int(query(f"SELECT count(*) FROM rec_book_preferences WHERE user_id={actor1} AND hidden AND expires_at>now();")) >= 64

results = []
failures = 0
REPEATS = 9
for family, cases in (("hydrate", hydrate_cases), ("rec", rec_cases)):
    types, variants = families[family]
    names = list(variants)
    for mode in ("auto", "force_custom_plan", "force_generic_plan"):
        for case, (binds, expected_count) in cases.items():
            dest = out / f"{family}-{mode}-{case}"
            dest.mkdir()
            sql = [
                "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;",
                "SET LOCAL statement_timeout='5s';",
                "SET LOCAL lock_timeout='75ms';",
                f"SET LOCAL plan_cache_mode='{mode}';",
                r"\pset null <NULL>",
            ]
            for name in names:
                sql.append(f"PREPARE {name}({types}) AS {variants[name].rstrip(';')};")
            for name in names:
                sql.extend([f"\\o {dest}/{name}.rows", f"EXECUTE {name}({binds});"])
            # Prime each prepared statement with six additional executions, so
            # auto may make its normal custom/generic decision before timings.
            sql.append(r"\o /dev/null")
            for _ in range(6):
                for name in names:
                    sql.append(f"EXECUTE {name}({binds});")
            # Rotate and reverse order; each variant sees the same fixed snapshot.
            for i in range(REPEATS):
                order = names[i % len(names):] + names[:i % len(names)]
                if i % 2:
                    order.reverse()
                for name in order:
                    sql.extend([
                        f"\\o {dest}/{name}-{i}.json",
                        "EXPLAIN (ANALYZE, BUFFERS, SETTINGS, TIMING OFF, FORMAT JSON) "
                        f"EXECUTE {name}({binds});",
                    ])
            sql.extend([
                f"\\o {dest}/prepared.tsv",
                "SELECT name,generic_plans,custom_plans FROM pg_prepared_statements ORDER BY name;",
                r"\o",
                "ROLLBACK;",
            ])
            row = {"books": scale, "family": family, "mode": mode, "case": case, "ok": False}
            try:
                proc = subprocess.run(cmd, input="\n".join(sql) + "\n",
                                      text=True, capture_output=True, timeout=180)
                (dest / "stderr.txt").write_text(proc.stderr)
                if proc.returncode:
                    raise RuntimeError(f"psql exit {proc.returncode}")
                def values(name):
                    lines = (dest / f"{name}.rows").read_text().splitlines()
                    return sorted(lines) if family == "hydrate" else lines
                baseline = values("original")
                if expected_count is not None:
                    assert len(baseline) == expected_count, (case, len(baseline), expected_count)
                elif family == "hydrate":
                    assert 0 < len(baseline) <= 512
                for name in names[1:]:
                    assert values(name) == baseline, f"exact parity mismatch: {name}"
                measured = {}
                for name in names:
                    plans = [json.loads((dest / f"{name}-{i}.json").read_text())[0] for i in range(REPEATS)]
                    total = [p["Planning Time"] + p["Execution Time"] for p in plans]
                    assert all(int(p["Plan"]["Actual Rows"]) == len(baseline) for p in plans)
                    measured[name] = {
                        "median_plan_ms": statistics.median(p["Planning Time"] for p in plans),
                        "median_exec_ms": statistics.median(p["Execution Time"] for p in plans),
                        "median_total_ms": statistics.median(total),
                        "max_total_ms": max(total),
                        "median_buffers": statistics.median(
                            p["Plan"].get("Shared Hit Blocks", 0) +
                            p["Plan"].get("Shared Read Blocks", 0) for p in plans),
                    }
                row.update(ok=True, rows=len(baseline), variants=measured,
                           prepared=(dest / "prepared.tsv").read_text().splitlines())
            except (subprocess.TimeoutExpired, RuntimeError, AssertionError, OSError, ValueError, KeyError) as error:
                row["error"] = str(error)[:300]
                failures += 1
            results.append(row)
            print("HOME_QUERY_SHAPES", json.dumps(row), flush=True)
(out / "results.json").write_text(json.dumps(results, indent=2) + "\n")
assert len(results) == 33 and failures == 0, (len(results), failures)
print("HOME_QUERY_SHAPES_PARITY_OK", scale, len(results), flush=True)
