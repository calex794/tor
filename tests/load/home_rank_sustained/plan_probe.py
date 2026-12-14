"""Inspect exact serving SQL after HTTP screening on the disposable database."""
import json
import os
from pathlib import Path
import re
import subprocess
import sys

out = Path(sys.argv[1]) / "plans"
out.mkdir()
root = Path("crates")
hydrate = (root / "ads/src/repositories/editorial/home_rank/hydrate.sql").read_text()
feedback = root / "recommendations/src/repositories/feedback"
discovery = (feedback / "discovery.rs").read_text()
serving = (feedback / "serving.rs").read_text()
cte = re.search(r'ACTOR_DISCOVERY_CTE: &str = r#"(.*?)"#;', discovery, re.S)
assert cte, "discovery CTE changed"
start = serving.index("// The actor is used only for current discovery rights")
matches = re.findall(r'"\{ACTOR_DISCOVERY_CTE\}(.*?)"\s*\)', serving[start:], re.S)
assert len(matches) == 1, "REC catalogue SQL extraction must be unique"
rec = cte[1] + matches[0]
assert "ORDER BY b.created_at DESC,b.id DESC LIMIT $3" in rec
assert "WHERE b.id=ANY($3::bigint[])" in hydrate

url = os.environ["TEST_DATABASE_URL"]
assert os.environ["GITHUB_ACTIONS"] == "true"
assert os.environ["GITHUB_HEAD_REF"] == "i/tor-home-plan-ab-01"
assert url == "postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci"

# Use only the synthetic fixtures. No credential or actual reader input.
prefix = """
SELECT id AS actor FROM users
WHERE email_normalized='home-load-reader-1@example.invalid'
\\gset
SELECT array_agg(id ORDER BY id)::text AS ids FROM (
    SELECT generate_series(4051,4306) AS id
    UNION ALL SELECT generate_series(999745,1000000)
) a
\\gset
"""
results = []
for mode in ("force_custom_plan", "force_generic_plan"):
    for cohort in ("guest", "member"):
        actor = "NULL::bigint" if cohort == "guest" else ":'actor'::bigint"
        digest = ("NULL::bytea" if cohort == "guest" else
                  "sha256(convert_to(lpad('1',43,'0'),'UTF8'))")
        for name, types, query, binds in (
            ("hydrate", "bigint,bytea,bigint[]", hydrate,
             f"{actor},{digest},:'ids'::bigint[]"),
            ("rec", "bigint,bigint,bigint,bigint", rec,
             f"{actor},NULL::bigint,10,1000000000"),
        ):
            key = f"{mode}-{cohort}-{name}"
            sql = (prefix + "BEGIN READ ONLY;\n"
                   "SET LOCAL statement_timeout='5s';\n"
                   "SET LOCAL lock_timeout='75ms';\n"
                   f"SET LOCAL plan_cache_mode='{mode}';\n"
                   f"PREPARE probe({types}) AS {query.strip().rstrip(';')};\n"
                   "EXPLAIN (ANALYZE, BUFFERS, SETTINGS, FORMAT JSON) "
                   f"EXECUTE probe({binds});\nROLLBACK;\n")
            row = {"mode": mode, "cohort": cohort, "query": name, "ok": False}
            try:
                result = subprocess.run(
                    ["psql", "-X", "-qAt", "-v", "ON_ERROR_STOP=1", url],
                    input=sql, text=True, capture_output=True, timeout=25,
                )
                (out / f"{key}.stderr").write_text(result.stderr)
                if result.returncode:
                    row["error"] = "psql failure; see stderr"
                else:
                    parsed = json.loads(result.stdout)
                    # Plans only use synthetic actor/digest and fixture IDs.
                    (out / f"{key}.json").write_text(json.dumps(parsed, indent=2))
                    plan = parsed[0]
                    row.update(ok=True, planning_ms=plan["Planning Time"],
                               execution_ms=plan["Execution Time"],
                               actual_rows=plan["Plan"]["Actual Rows"],
                               shared_hit_blocks=plan["Plan"].get("Shared Hit Blocks", 0),
                               shared_read_blocks=plan["Plan"].get("Shared Read Blocks", 0),
                               temp_read_blocks=plan["Plan"].get("Temp Read Blocks", 0),
                               temp_written_blocks=plan["Plan"].get("Temp Written Blocks", 0))
            except (subprocess.TimeoutExpired, ValueError, KeyError) as error:
                row["error"] = type(error).__name__
            results.append(row)
(out / "results.json").write_text(json.dumps(results, indent=2) + "\n")
