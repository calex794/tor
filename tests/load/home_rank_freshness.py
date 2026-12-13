"""Diagnostic transactional generation gate; no runtime cache or deployment."""
import json
import os
import select
import subprocess
from pathlib import Path

import home_organic_parity as legacy
import home_rank_pg as rank

OUT = Path(os.environ["HOME_ORGANIC_EVIDENCE"])
REV = "SELECT revision FROM public.home_rank_probe_epoch WHERE singleton"
STAMP = "SELECT json_build_array(revision, floor(extract(epoch FROM now())*1000000)::bigint) FROM public.home_rank_probe_epoch WHERE singleton"
BEGIN = ("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY; "
         "SET LOCAL statement_timeout='5s'; SET LOCAL lock_timeout='75ms';\n")


def token_sql(as_of="now()"):
    # The source snapshot contains both the active campaign winner and pacing
    # eligibility. Either can change with time even without a database write.
    return f"""
WITH clock AS (SELECT {as_of} AS at),
edges AS (
    SELECT starts_at AS edge FROM public.editorial_campaigns
    WHERE slot='home_promo_strip' AND status='active'
    UNION ALL
    SELECT ends_at FROM public.editorial_campaigns
    WHERE slot='home_promo_strip' AND status='active'
)
SELECT json_build_array(e.revision,
 floor(extract(epoch FROM clock.at)*1000000)::bigint,
 least(
   ((floor((extract(epoch FROM clock.at)-900)/3600)+1)*3600+900)*1000000,
   coalesce((SELECT min(extract(epoch FROM edge)*1000000)
             FROM edges WHERE edge>clock.at), 'Infinity'::numeric)
 )::bigint)
FROM public.home_rank_probe_epoch e CROSS JOIN clock WHERE e.singleton;
"""


def permits(token, stamp):
    return token[0] == stamp[0] and token[1] <= stamp[1] < token[2]


def capture():
    rows = legacy.psql(BEGIN + rank.prepared() + "\n" + token_sql()
                       + "\\echo BOOKS\nEXECUTE book_snapshot;\nROLLBACK;").splitlines()
    legacy.require(len(rows) > 2 and rows[1] == "BOOKS", "capture framing")
    token = json.loads(rows[0])
    legacy.require(token[1] < token[2], "empty validity window")
    return token, [json.loads(row) for row in rows[2:]]


def request(generation, actor="NULL", digest="NULL"):
    token, books = generation
    rows = legacy.psql(BEGIN + rank.prepared() + "\n" + STAMP + ";"
        + f"\n\\echo STATE\nEXECUTE viewer_state({actor},{digest});"
        + f"\n\\echo HIDDEN\nEXECUTE hidden_ids({actor});"
        + f"\n\\echo VISIBLE\nEXECUTE live_visible({actor},{digest});"
        + f"\n\\echo ORACLE\nEXECUTE m0_json({actor},{digest},256,512,192);"
        + "\nROLLBACK;").splitlines()
    stamp = json.loads(rows[0])
    if not permits(token, stamp):
        # Never pass stale candidate IDs to the replay path. The full SQL
        # oracle is executed for comparison only, not a proposed fallback.
        return {"accepted": False, "revision": stamp[0], "rows": None}
    a,b,c,d = [rows.index(mark) for mark in ("STATE", "HIDDEN", "VISIBLE", "ORACLE")]
    legacy.require(a == 1 and b == 3 and a < b < c < d, "request framing")
    state = json.loads(rows[a+1])
    hidden = [int(x) for x in rows[b+1:c]]
    visible = [int(x) for x in rows[c+1:d]]
    expected = [json.loads(x) for x in rows[d+1:]]
    actual, selected, _, _ = rank.replay(state, hidden, books)
    legacy.require(actual == visible, "fresh generation visibility mismatch")
    legacy.require(sorted(selected, key=lambda x:x[0]) == sorted(expected, key=lambda x:x[0]),
                   "fresh generation complete row mismatch")
    return {"accepted": True, "revision": stamp[0], "rows": len(selected),
            "visible": len(visible), "hidden": len(hidden), "level": state[3]}


def change(sql, commit=True):
    legacy.psql("BEGIN; SET LOCAL statement_timeout='5s'; " + sql
                + ("\nCOMMIT;" if commit else "\nROLLBACK;"))


def record(evidence, label, result, accepted, rows=None):
    legacy.require(result["accepted"] == accepted, label + ": wrong freshness decision")
    if rows is not None:
        legacy.require(result["rows"] == rows, label + ": wrong row count")
    row = {"case": label, **result}
    evidence.append(row)
    (OUT/"rank-freshness.json").write_text(json.dumps(evidence, indent=2)+"\n")
    print("HOME_RANK_FRESHNESS_CASE", json.dumps(row), flush=True)


def overlapping_hold():
    # A real RR reader remains on the original revision while a different
    # connection commits a hold. No scheduling sleeps.
    cmd = ["stdbuf", "-oL", "-eL", "psql", "-X", "-qAt", "-w",
           "-v", "ON_ERROR_STOP=1", "-d", legacy.APP]
    proc = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, text=True, bufsize=1)
    query = ("SELECT revision, (SELECT admin_hold FROM books WHERE id=99961) "
             "FROM public.home_rank_probe_epoch WHERE singleton;")

    def read(sql):
        proc.stdin.write(sql+"\n")
        proc.stdin.flush()
        ready, _, _ = select.select([proc.stdout], [], [], 10)
        legacy.require(bool(ready), "overlap read deadline")
        line = proc.stdout.readline().strip()
        legacy.require(line.endswith("|f"), "unexpected pinned reader state: "+line)
        return line

    try:
        initial = read(BEGIN + query)
        change("UPDATE books SET admin_hold=true WHERE id=99961;")
        legacy.require(read(query) == initial, "revision changed within RR snapshot")
        fresh = legacy.psql(query)
        legacy.require(fresh.endswith("|t") and int(fresh.split("|")[0]) > int(initial.split("|")[0]),
                       "committed source and revision not visible together")
        return {"before": int(initial.split("|")[0]), "after": int(fresh.split("|")[0])}
    finally:
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=3)


def clock_edges():
    # Logical clock probes, not a claim that wall-clock scheduling was tested.
    # Seeded active campaigns all share start/end; inspect exact microsecond
    # boundary and the next hourly pacing cutoff without any database mutation.
    start, end = map(int, legacy.psql("""
        SELECT floor(extract(epoch FROM min(starts_at))*1000000)::bigint,
               floor(extract(epoch FROM max(ends_at))*1000000)::bigint
        FROM editorial_campaigns WHERE slot='home_promo_strip' AND status='active';
    """).split("|"))
    for name, edge in (("campaign-start", start), ("campaign-end", end)):
        before = json.loads(legacy.psql(token_sql(f"to_timestamp({edge-1}::numeric/1000000)")))
        at = json.loads(legacy.psql(token_sql(f"to_timestamp({edge}::numeric/1000000)")))
        legacy.require(before[2] == edge and at[1] == edge and at[2] > edge,
                       name+": missing exact time edge")
        legacy.require(before[0] == at[0] and not permits(before, at[:2]),
                       name+": stale generation accepted")
    # After all seeded campaigns expire, only the pacing clock bounds a token.
    cutoff = ((end//1000000 - 900)//3600 + 1)*3600 + 900
    cutoff *= 1000000
    before = json.loads(legacy.psql(token_sql(f"to_timestamp({cutoff-1}::numeric/1000000)")))
    at = json.loads(legacy.psql(token_sql(f"to_timestamp({cutoff}::numeric/1000000)")))
    legacy.require(before[2] == cutoff and not permits(before, at[:2]),
                   "pacing boundary not fenced")
    legacy.require(not permits(at, [at[0], at[1]-1]), "clock reversal not fenced")
    print("HOME_RANK_CLOCK_PASS start/end/pacing/clock reversal", flush=True)


def main():
    legacy.check_guard()
    OUT.mkdir(parents=True, exist_ok=True)
    legacy.psql(Path("tests/load/home_rank_epoch.sql").read_text(), True)
    grants = legacy.psql("""
        SELECT has_table_privilege('tor_app','public.home_rank_probe_epoch','SELECT'),
               has_table_privilege('tor_app','public.home_rank_probe_epoch','UPDATE'),
               has_function_privilege('tor_app','public.home_rank_probe_bump()','EXECUTE');
    """)
    legacy.require(grants == "t|f|f", "unsafe epoch permissions")
    clock_edges()
    evidence = []
    _, uid, digest = legacy.authority_cases()
    generation = capture()
    record(evidence, "initial-guest", request(generation), True, 512)
    member = request(generation, uid, digest)
    record(evidence, "same-generation-member", member, True, 512)
    change("UPDATE books SET admin_hold=true WHERE id=99961;", commit=False)
    record(evidence, "rollback-hold", request(generation), True, 512)

    overlap = overlapping_hold()
    print("HOME_RANK_OVERLAP_PASS", json.dumps(overlap), flush=True)
    record(evidence, "committed-hold-reject-old", request(generation), False)
    generation = capture()
    record(evidence, "refreshed-hold", request(generation), True, 512)
    change("UPDATE books SET admin_hold=false WHERE id=99961;")
    record(evidence, "unhold-reject-old", request(generation), False)
    generation = capture()
    change("""
        INSERT INTO book_recommendation_audiences(book_id,audience)
        VALUES(4060,'adult') ON CONFLICT(book_id) DO UPDATE SET audience=excluded.audience;
    """)
    record(evidence, "audience-reject-old", request(generation), False)
    generation = capture()
    record(evidence, "refreshed-audience", request(generation, uid, digest), True, 512)
    change("""
        SELECT set_config('tor.editorial_session',repeat('a7',32),true);
        UPDATE editorial_campaigns SET status='paused', revision=revision+1, updated_at=now()
        WHERE book_id=4052 AND slot='home_promo_strip' AND status='active';
    """)
    record(evidence, "campaign-reject-old", request(generation), False)
    generation = capture()
    record(evidence, "refreshed-campaign", request(generation), True, 512)

    # Per-viewer authority must be read freshly, not coupled to the global
    # snapshot revision. These changes must not invalidate everybody's index.
    before = request(generation, uid, digest)
    change(f"UPDATE rec_book_preferences SET hidden=false, revision=revision+1 WHERE user_id={uid} AND book_id=99961;")
    after = request(generation, uid, digest)
    record(evidence, "live-hide-change", after, True, 512)
    legacy.require(after["hidden"] == before["hidden"]-1, "Hide fixture did not change")
    change(f"UPDATE users SET adult_enabled=true WHERE id={uid};")
    adult = request(generation, uid, digest)
    record(evidence, "live-tier-change", adult, True, 512)
    legacy.require(adult["level"] == 1, "live tier not observed")
    change(f"UPDATE sessions SET revoked_at=now() WHERE user_id={uid} AND token_hash={digest};")
    record(evidence, "live-session-revocation", request(generation, uid, digest), True, 0)
    record(evidence, "other-guest-unaffected", request(generation), True, 512)
    legacy.require(len(evidence) == 14, "missing freshness cases")
    print("HOME_RANK_FRESHNESS_PASS 14 decisions; MVCC, grants, 4 logical clock gates", flush=True)


if __name__ == "__main__":
    main()
