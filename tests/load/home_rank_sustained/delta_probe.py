"""Exact full-snapshot vs journal-keyed snapshot on installed PG18 fixture."""
import json
import os
from pathlib import Path
import re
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
assert os.environ["GITHUB_HEAD_REF"] == "i/tor-home-delta-journal-01"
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
(out / "full.sql").write_text(full + "\n")
(out / "delta.sql").write_text(delta + "\n")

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
SELECT span,in_window,seen,barrier,(SELECT count(*) FROM ci_delta_keys) AS keys,
       CASE WHEN NOT in_window THEN 'time_edge'
            WHEN span<0 OR seen<>span THEN 'gap'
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
        sql.extend([
            f"\\o {dest}/delta.json",
            "EXPLAIN (ANALYZE, BUFFERS, TIMING OFF, FORMAT JSON) " + delta + ";",
            r"\o",
            "DELETE FROM ci_cache c USING ci_delta_keys k WHERE c.id=k.book_id;",
            "INSERT INTO ci_cache SELECT * FROM " + relation(delta) + ";",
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
        row["delta"] = plan(dest / "delta.json")
    rows.append(row)
    print("HOME_DELTA_RESULT", json.dumps(row), flush=True)
(out / "results.json").write_text(json.dumps(rows, indent=2) + "\n")
assert result.stdout.count("HOME_DELTA_CASE_PASS ") == len(cases)
print("HOME_DELTA_PARITY_OK", scale, len(cases), flush=True)
