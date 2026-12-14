"""Exact full-snapshot vs journal-keyed snapshot on installed PG18 fixture."""
import json
import os
from pathlib import Path
import re
import statistics
import subprocess
import sys

out = Path(sys.argv[1]).resolve() / "delta"
out.mkdir()
assert re.fullmatch(r"[A-Za-z0-9_./-]+", str(out))
scale = int(sys.argv[2])
assert scale in (100000, 1000000)
url = os.environ["TEST_DATABASE_URL"]
assert os.environ["GITHUB_ACTIONS"] == "true"
assert os.environ["GITHUB_EVENT_NAME"] == "pull_request"
assert os.environ["GITHUB_REPOSITORY"] == "calex794/tor"
assert os.environ["GITHUB_HEAD_REF"] == "i/tor-home-delta-retention-01"
assert url == "postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci"

root = Path("crates/ads/src/repositories/editorial/home_rank")
full = (root / "snapshot.sql").read_text().strip().rstrip(";")
token = (root / "token.sql").read_text().strip().rstrip(";")


def replace_once(sql, old, new):
    assert sql.count(old) == 1, old
    return sql.replace(old, new, 1)


ids = "ARRAY(SELECT book_id FROM pg_temp.ci_delta_keys)"
delta = replace_once(
    full,
    "AND c.starts_at<=now() AND c.ends_at>now()",
    "AND c.starts_at<=now() AND c.ends_at>now() AND c.book_id=ANY(" + ids + ")",
)
delta = replace_once(
    delta,
    "LEFT JOIN live_campaigns c ON c.book_id=b.id ORDER BY b.id LIMIT 1001001",
    "LEFT JOIN live_campaigns c ON c.book_id=b.id WHERE b.id=ANY(" + ids + ")"
    " ORDER BY b.id LIMIT 1001001",
)
# D1 drives the existing security-barrier eligibility view from the bounded
# key set. D2 also drives the campaign winner from each actual Book. Retain
# the exact source projection and the original full query as independent oracle.
tail = (
    "FROM books b LEFT JOIN rec_materializable_books v ON v.id=b.id\n"
    "LEFT JOIN live_campaigns c ON c.book_id=b.id WHERE b.id=ANY(" + ids + ")"
    " ORDER BY b.id LIMIT 1001001"
)
driver = """FROM pg_temp.ci_delta_keys k
CROSS JOIN LATERAL (
    SELECT book.* FROM books book WHERE book.id=k.book_id OFFSET 0
) b
LEFT JOIN LATERAL (
    SELECT candidate.access_level FROM rec_materializable_books candidate
    WHERE candidate.id=b.id OFFSET 0
) v ON true"""
keyed_view = replace_once(
    delta, tail,
    driver + "\nLEFT JOIN live_campaigns c ON c.book_id=b.id ORDER BY b.id LIMIT 1001001",
)
campaign = re.search(
    r"WITH live_campaigns AS MATERIALIZED \(\s*(SELECT DISTINCT ON\(c.book_id\).*?)\s*\)\s*SELECT b.id,",
    full, re.S,
)
assert campaign
winner = replace_once(campaign[1], "SELECT DISTINCT ON(c.book_id)", "SELECT")
winner = replace_once(winner, "AND c.starts_at<=now() AND c.ends_at>now()",
                      "AND c.starts_at<=now() AND c.ends_at>now() AND c.book_id=b.id")
winner = replace_once(winner, "ORDER BY c.book_id,c.priority DESC,c.id",
                      "ORDER BY c.priority DESC,c.id LIMIT 1")
# Remove the unused global CTE in D2; only the per-key winner remains.
keyed_winner = replace_once(
    full[campaign.end()-len("SELECT b.id,"):],
    "FROM books b LEFT JOIN rec_materializable_books v ON v.id=b.id\n"
    "LEFT JOIN live_campaigns c ON c.book_id=b.id ORDER BY b.id LIMIT 1001001",
    driver + "\nLEFT JOIN LATERAL (\n" + winner + "\n) c ON true ORDER BY b.id LIMIT 1001001",
)
variants = {"original_delta": delta, "keyed_view": keyed_view, "keyed_winner": keyed_winner}
(out / "full.sql").write_text(full + "\n")
for label, query in variants.items():
    (out / f"{label}.sql").write_text(query + "\n")
REPEATS = 5

# Independent full oracle retains the exact installed snapshot query,
# including raw public ID bounds and ineligible rows, rather than only
# currently selected/visible cards. The temp cache simulates numeric source
# rows, NOT a Rust incremental ordered index.
new_id = scale + 100
cases = [
    ("metadata_noop", "UPDATE books SET title=title||' edited' WHERE id=100;"
     "UPDATE books SET created_at=created_at WHERE id=100;", 0, "delta", 0),
    ("held_order", "UPDATE books SET created_at=created_at+interval '1 second' WHERE id=4001 AND admin_hold;", 1, "delta", 1),
    ("public_order", "UPDATE books SET created_at=created_at+interval '1 second' WHERE id=100 AND NOT admin_hold;", 1, "delta", 1),
    ("hold", "UPDATE books SET admin_hold=true WHERE id=101;", 1, "delta", 1),
    ("unhold", "UPDATE books SET admin_hold=false WHERE id=101;", 1, "delta", 1),
    ("audience_insert", "INSERT INTO book_recommendation_audiences(book_id,audience) VALUES(102,'adult');", 1, "delta", 1),
    ("audience_delete", "DELETE FROM book_recommendation_audiences WHERE book_id=102;", 1, "delta", 1),
    ("campaign_priority", """
BEGIN;
SELECT set_config('tor.editorial_session',repeat('a7',32),true) IS NOT NULL;
UPDATE editorial_campaigns SET priority=CASE WHEN priority=49 THEN 48 ELSE 49 END,
  revision=revision+1,updated_at=now()
WHERE id=(SELECT min(id) FROM editorial_campaigns WHERE book_id=4051 AND slot='home_promo_strip');
COMMIT;
""", 1, "delta", 1),
    ("new_book", f"INSERT INTO books(id,source_identity,target_language,title,visibility,access_level)"
     f" VALUES({new_id},'ci:delta:insert','ru','Delta new','public','basic');", 1, "delta", 1),
    ("delete_book", f"DELETE FROM books WHERE id={new_id};", 1, "delta", 1),
    ("rollback", "BEGIN; UPDATE books SET created_at=created_at+interval '1 second' WHERE id=103; ROLLBACK;", 0, "delta", 0),
    ("two_statements", "BEGIN; UPDATE books SET created_at=created_at+interval '1 second' WHERE id=104;"
     "UPDATE books SET created_at=created_at+interval '1 second' WHERE id=104; COMMIT;", 2, "delta", 1),
    ("bulk_barrier", "UPDATE books SET created_at=created_at+interval '1 second' WHERE id BETWEEN 10001 AND 11025;", 1, "barrier", 0),
    ("after_barrier", "UPDATE books SET created_at=created_at+interval '1 second' WHERE id=105;", 1, "delta", 1),
    ("batch_64", "UPDATE books SET created_at=created_at+interval '1 second' WHERE id BETWEEN 4001 AND 4064;", 1, "delta", 64),
    ("batch_512", "UPDATE books SET created_at=created_at+interval '1 second' WHERE id BETWEEN 4051 AND 4562;", 1, "delta", 512),
    ("batch_1024", "UPDATE books SET created_at=created_at+interval '1 second' WHERE id BETWEEN 10001 AND 11024;", 1, "delta", 1024),
    ("tier_adult", "UPDATE books SET access_level='adult' WHERE id=106;", 1, "delta", 1),
    ("tier_pro_adult", "UPDATE books SET access_level='pro_adult' WHERE id=106;", 1, "delta", 1),
    ("tier_restore", "UPDATE books SET access_level='basic' WHERE id=106;", 1, "delta", 1),
]

def relation(sql):
    return "(" + sql + ") s(id,created,tier,is_public,campaign)"


sql = [
    "DO $$ BEGIN IF current_database()<>'tor_ci' OR current_user<>'tor_app' "
    "THEN RAISE EXCEPTION 'wrong role/database'; END IF; END $$;",
    "SET statement_timeout='30s';",
    "SET lock_timeout='75ms';",
    "BEGIN ISOLATION LEVEL REPEATABLE READ;",
    "CREATE TEMP TABLE ci_cache AS SELECT * FROM " + relation(full) + ";",
    "ALTER TABLE ci_cache ADD PRIMARY KEY(id);",
    "CREATE TEMP TABLE ci_meta AS SELECT * FROM (" + token + ") t(revision,lower_stamp,upper_stamp);",
    "COMMIT;",
    "DO $$ BEGIN IF (SELECT count(*) FROM ci_cache)<>" + str(scale) + " "
    "THEN RAISE EXCEPTION 'wrong source count'; END IF; END $$;",
    # Exercise refusal on a hypothetical unavailable prior revision, not a
    # mutation of journal data or authority. Real retention policy is separate.
    "DO $$ BEGIN IF (SELECT count(DISTINCT revision) FROM public.home_rank_ci_delta "
    "WHERE revision>(SELECT revision-1 FROM ci_meta) AND revision<=(SELECT revision FROM ci_meta))<>0 "
    "THEN RAISE EXCEPTION 'unexpected initial journal'; END IF; END $$;",
]
for name, mutation, revisions, expected_mode, keys in cases:
    dest = out / name
    dest.mkdir()
    sql.extend([
        r"\echo HOME_DELTA_CASE " + name,
        mutation,
        "BEGIN ISOLATION LEVEL REPEATABLE READ;",
        "CREATE TEMP TABLE ci_now ON COMMIT DROP AS SELECT * FROM (" + token + ") t(revision,lower_stamp,upper_stamp);",
        """
CREATE TEMP TABLE ci_range ON COMMIT DROP AS
SELECT n.revision-m.revision AS span,
       m.revision>=(SELECT floor_revision FROM public.home_rank_ci_retention WHERE singleton) AS retained,
       n.lower_stamp>=m.lower_stamp AND n.lower_stamp<m.upper_stamp AS in_window,
       (SELECT count(DISTINCT j.revision) FROM public.home_rank_ci_delta j
        WHERE j.revision>m.revision AND j.revision<=n.revision) AS seen,
       EXISTS(SELECT 1 FROM public.home_rank_ci_delta j
        WHERE j.revision>m.revision AND j.revision<=n.revision AND j.book_id=0) AS barrier
FROM ci_now n CROSS JOIN ci_meta m;
CREATE TEMP TABLE ci_delta_keys ON COMMIT DROP AS
SELECT DISTINCT j.book_id FROM public.home_rank_ci_delta j
CROSS JOIN ci_now n CROSS JOIN ci_meta m
WHERE j.revision>m.revision AND j.revision<=n.revision AND j.book_id>0
ORDER BY j.book_id LIMIT 1025;
CREATE TEMP TABLE ci_decision ON COMMIT DROP AS
SELECT span,retained,in_window,seen,barrier,(SELECT count(*) FROM ci_delta_keys) AS keys,
       CASE WHEN NOT in_window THEN 'time_edge'
            WHEN NOT retained OR span<0 OR seen<>span THEN 'gap'
            WHEN barrier THEN 'barrier'
            WHEN (SELECT count(*) FROM ci_delta_keys)>1024 THEN 'too_many'
            ELSE 'delta' END AS mode
FROM ci_range;
""",
        f"\\o {dest}/decision.json",
        "SELECT row_to_json(d) FROM ci_decision d;",
        r"\o",
        # Exact expected revision semantics from the existing E1 migration.
        "DO $$ BEGIN IF NOT EXISTS(SELECT 1 FROM ci_decision WHERE span="
        + str(revisions) + " AND mode='" + expected_mode + "' AND keys="
        + str(keys) + ") THEN RAISE EXCEPTION 'unexpected journal decision'; END IF; END $$;",
        f"\\o {dest}/full.json",
        "EXPLAIN (ANALYZE, BUFFERS, TIMING OFF, FORMAT JSON) " + full + ";",
        r"\o",
    ])
    if expected_mode == "delta":
        # Analyze the real changed-key relation so the planner knows the size.
        sql.append("ANALYZE ci_delta_keys;")
        # Same fixed snapshot, rotate/reverse measurement order. No variant
        # can win by returning fewer columns/rows or a different campaign.
        names = list(variants)
        for label, query in variants.items():
            sql.append(f"CREATE TEMP TABLE ci_{label} ON COMMIT DROP AS SELECT * FROM " + relation(query) + ";")
        for label in names[1:]:
            sql.append("DO $$ BEGIN IF EXISTS((SELECT * FROM ci_original_delta EXCEPT ALL SELECT * FROM ci_"
                       + label + ") UNION ALL (SELECT * FROM ci_" + label
                       + " EXCEPT ALL SELECT * FROM ci_original_delta)) "
                       "THEN RAISE EXCEPTION 'delta variant mismatch: " + label + "'; END IF; END $$;")
        for repeat in range(REPEATS):
            order = names[repeat % len(names):] + names[:repeat % len(names)]
            if repeat % 2:
                order.reverse()
            for label in order:
                sql.extend([
                    f"\\o {dest}/{label}-{repeat}.json",
                    "EXPLAIN (ANALYZE, BUFFERS, TIMING OFF, FORMAT JSON) " + variants[label] + ";",
                    r"\o",
                ])
        sql.extend([
            "DELETE FROM ci_cache c USING ci_delta_keys k WHERE c.id=k.book_id;",
            "INSERT INTO ci_cache SELECT * FROM ci_keyed_winner;",
        ])
    else:
        sql.extend(["TRUNCATE ci_cache;", "INSERT INTO ci_cache SELECT * FROM " + relation(full) + ";"])
    sql.extend([
        # Full oracle is re-read in this SAME transaction and compared by
        # primary key and all numeric fields. Ineligible source rows count.
        "CREATE TEMP TABLE ci_shadow ON COMMIT DROP AS SELECT * FROM " + relation(full) + ";",
        """
DO $parity$
BEGIN
    IF EXISTS(
        SELECT 1 FROM ci_cache c FULL JOIN ci_shadow s USING(id)
        WHERE c.id IS NULL OR s.id IS NULL
           OR (c.created,c.tier,c.is_public,c.campaign)
              IS DISTINCT FROM (s.created,s.tier,s.is_public,s.campaign)
    ) THEN
        RAISE EXCEPTION 'incremental source snapshot differs from full oracle';
    END IF;
    IF (SELECT count(*) FROM ci_cache)<>(SELECT count(*) FROM ci_shadow) THEN
        RAISE EXCEPTION 'source cardinality mismatch';
    END IF;
END
$parity$;
TRUNCATE ci_meta;
INSERT INTO ci_meta SELECT * FROM ci_now;
COMMIT;
""",
        r"\echo HOME_DELTA_CASE_PASS " + name,
    ])

command = ["psql", "-X", "-qAt", "-v", "ON_ERROR_STOP=1", url]
(out / "probe.sql").write_text("\n".join(sql) + "\n")
result = subprocess.run(command, input="\n".join(sql) + "\n", text=True,
                        capture_output=True, timeout=900)
(out / "stdout.txt").write_text(result.stdout)
(out / "stderr.txt").write_text(result.stderr)
print(result.stdout, flush=True)
if result.returncode:
    print(result.stderr, file=sys.stderr, flush=True)
    raise SystemExit(result.returncode)


def plan(path):
    value = json.loads(path.read_text())[0]
    return {"planning_ms": value["Planning Time"],
            "execution_ms": value["Execution Time"],
            "rows": value["Plan"]["Actual Rows"],
            "buffers": value["Plan"].get("Shared Hit Blocks", 0)
            + value["Plan"].get("Shared Read Blocks", 0)}


rows = []
for name, _, revisions, expected_mode, keys in cases:
    dest = out / name
    decision = json.loads((dest / "decision.json").read_text())
    row = {"books": scale, "case": name, "decision": decision,
           "full": plan(dest / "full.json"), "parity": True}
    if expected_mode == "delta":
        row["variants"] = {}
        for label in variants:
            measured = [plan(dest / f"{label}-{i}.json") for i in range(REPEATS)]
            assert all(p["rows"] == measured[0]["rows"] for p in measured)
            row["variants"][label] = {
                "median_total_ms": statistics.median(p["planning_ms"] + p["execution_ms"] for p in measured),
                "median_exec_ms": statistics.median(p["execution_ms"] for p in measured),
                "median_buffers": statistics.median(p["buffers"] for p in measured),
                "max_total_ms": max(p["planning_ms"] + p["execution_ms"] for p in measured),
                "rows": measured[0]["rows"],
            }
        assert len({p["rows"] for p in row["variants"].values()}) == 1
        if keys == 1 and row["variants"]["keyed_winner"]["rows"] == 1:
            row["bounded_probe"] = row["variants"]["keyed_winner"]["median_buffers"] <= 512
    rows.append(row)
    print("HOME_DELTA_RESULT", json.dumps(row), flush=True)
(out / "results.json").write_text(json.dumps(rows, indent=2) + "\n")
assert result.stdout.count("HOME_DELTA_CASE_PASS ") == len(cases)
print("HOME_DELTA_PARITY_OK", scale, len(cases), flush=True)
# Screening threshold, not production release acceptance. Preserve evidence
# even on regression: an exact result with catalogue-sized work is not a win.
bounded = [row for row in rows if "bounded_probe" in row]
print("HOME_DELTA_BOUNDED", scale, sum(row["bounded_probe"] for row in bounded),
      len(bounded), flush=True)
assert bounded and all(row["bounded_probe"] for row in bounded), "per-key SQL still touches too many shared buffers"
