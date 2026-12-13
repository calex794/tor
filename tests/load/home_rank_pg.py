"""M9b versus exact M0 on one disposable PostgreSQL snapshot per case."""
import hashlib
import json
import os
import subprocess
import time
from pathlib import Path

import home_organic_parity as legacy

OUT = Path(os.environ["HOME_ORGANIC_EVIDENCE"])
BIN = Path(os.environ["HOME_RANK_BIN"])
M0 = legacy.QUERIES["m0"]
FIELDS = ("book_id", "title", "owner_user_id", "campaign_id", "revision",
          "priority", "daily_view_target", "pacing_eligible", "bucket", "now_epoch")


def prepared():
    prefix, rest = M0.split(",\n             live_campaigns AS", 1)
    campaigns = "WITH live_campaigns AS" + rest.split(", active AS MATERIALIZED", 1)[0]
    legacy.require(campaigns.endswith(")"), "live campaign extraction drift")
    row = ",".join("p." + name for name in FIELDS)
    return f"""
PREPARE m0_json(bigint,bytea,bigint,bigint,bigint) AS
SELECT json_build_array({row}) FROM ({M0}) p;
PREPARE live_visible(bigint,bytea) AS
{prefix} SELECT id FROM visible ORDER BY id;
PREPARE viewer_state(bigint,bytea) AS
SELECT json_build_array(
 floor(extract(epoch FROM now())/300)::bigint,
 floor(extract(epoch FROM now()))::bigint,
 $1 IS NULL OR EXISTS(
   SELECT 1 FROM users u JOIN sessions s ON s.user_id=u.id
   WHERE u.id=$1 AND u.account_state='active' AND s.token_hash=$2
     AND s.revoked_at IS NULL AND s.expires_at>now()),
 CASE WHEN EXISTS(
   SELECT 1 FROM users u JOIN user_level_grants g ON g.user_id=u.id
   WHERE u.id=$1 AND u.account_state='active' AND g.level='pro_adult' AND g.is_active)
   THEN 2 WHEN EXISTS(
   SELECT 1 FROM users u WHERE u.id=$1 AND u.account_state='active' AND u.adult_enabled)
   THEN 1 ELSE 0 END);
PREPARE hidden_ids(bigint) AS
SELECT book_id FROM rec_book_preferences
WHERE user_id=$1 AND hidden AND expires_at>now() ORDER BY book_id;
PREPARE book_snapshot AS
{campaigns}
SELECT json_build_array(
 b.id,floor(extract(epoch FROM b.created_at)*1000000)::bigint,
 CASE v.access_level WHEN 'basic' THEN 0 WHEN 'adult' THEN 1
 WHEN 'pro_adult' THEN 2 ELSE 3 END,
 b.visibility='public' AND b.visibility_status='active'
 AND NOT b.admin_hold AND NOT b.is_deleted,
 c.campaign_id,c.revision,c.priority,c.daily_view_target,c.pacing_eligible,
 b.title,b.owner_user_id)
FROM books b LEFT JOIN rec_materializable_books v ON v.id=b.id
LEFT JOIN live_campaigns c ON c.book_id=b.id ORDER BY b.id;
"""


def snapshot(actor, digest, mutation):
    transaction = "BEGIN ISOLATION LEVEL REPEATABLE READ" + (";" if mutation else " READ ONLY;")
    start = time.monotonic_ns()
    lines = legacy.psql(
        transaction + "\nSET LOCAL statement_timeout='5s'; SET LOCAL lock_timeout='75ms';\n"
        + (mutation + "\n" if mutation else "") + prepared()
        + f"\n\\echo STATE\nEXECUTE viewer_state({actor},{digest});"
        + f"\n\\echo HIDDEN\nEXECUTE hidden_ids({actor});"
        + f"\n\\echo VISIBLE\nEXECUTE live_visible({actor},{digest});"
        + "\n\\echo BOOKS\nEXECUTE book_snapshot;"
        + f"\n\\echo ORACLE\nEXECUTE m0_json({actor},{digest},256,512,192);"
        + "\nROLLBACK;"
    ).splitlines()
    markers = [lines.index(name) for name in ("STATE", "HIDDEN", "VISIBLE", "BOOKS", "ORACLE")]
    legacy.require(markers == sorted(markers) and markers[1]-markers[0] == 2,
                   "snapshot framing")
    a,b,c,d,e = markers
    return (json.loads(lines[a+1]), [int(x) for x in lines[b+1:c]],
            [int(x) for x in lines[c+1:d]], [json.loads(x) for x in lines[d+1:e]],
            [json.loads(x) for x in lines[e+1:]], (time.monotonic_ns()-start)/1e6)


def replay(state, hidden, books):
    bucket, epoch, valid, level = state
    legacy.require(bucket >= 0 and epoch >= 0 and level in (0,1,2), "invalid state")
    ids = {book[0]: i for i, book in enumerate(books)}
    legacy.require(len(ids) == len(books) and 100000 <= len(books) <= 1001000,
                   "unexpected or duplicate catalogue")
    legacy.require(all(book[0] > 0 and book[1] >= 0 and
                       (book[4] is None or book[4] > 0) for book in books), "ID domain")
    ordinals = sorted(ids[i] for i in hidden if i in ids)
    legacy.require(len(set(ordinals)) == len(ordinals), "duplicate Hide")
    data = [f"{int(valid)} {level} {bucket} {len(books)}", " ".join(map(str,ordinals))]
    data.extend(f"{b[0]} {b[1]} {b[4] or 0} {b[2]} {int(b[3])}" for b in books)
    start = time.monotonic_ns()
    process = subprocess.run([str(BIN), "--pg-bridge"], input="\n".join(data)+"\n",
                             text=True, capture_output=True, timeout=30)
    elapsed = (time.monotonic_ns()-start)/1e6
    legacy.require(process.returncode == 0, process.stderr[-3000:])
    lines = [line.split("\t") for line in process.stdout.splitlines()]
    legacy.require(lines and lines[0][0] == "T" and len(lines[0]) == 4, "missing timing")
    timing = [int(x) for x in lines[0][1:]]
    visible, selected = [], []
    for line in lines[1:]:
        kind = line[0]
        if kind == "V" and len(line) == 2:
            visible.append(int(line[1]))
        elif kind in ("E", "O") and len(line) == 3:
            book_id, campaign = map(int,line[1:])
            b = books[ids[book_id]]
            legacy.require((campaign == b[4] and campaign > 0) if kind == "E"
                           else (campaign == 0 and b[4] is None), "wrong source")
            selected.append([book_id,b[9],b[10],b[4],b[5],b[6],b[7],
                             b[8] if kind == "E" else False,bucket,epoch])
        else:
            raise RuntimeError("unexpected bridge row")
    return visible, selected, timing, elapsed


def compare(case):
    label, actor, digest, *mutation = case
    state, hidden, visible, books, expected, snapshot_ms = snapshot(
        actor, digest, mutation[0] if mutation else None)
    actual_visible, selected, timing, replay_ms = replay(state, hidden, books)
    legacy.require(actual_visible == visible, f"{label}: entire visible ID set differs")
    expected = sorted(expected, key=lambda row: row[0])
    selected.sort(key=lambda row: row[0])
    legacy.require(len({r[0] for r in selected}) == len(selected), f"{label}: duplicate")
    legacy.require(len(selected) <= 512 and sum(r[3] is not None for r in selected) <= 256,
                   f"{label}: candidate cap")
    legacy.require(selected == expected, f"{label}: metadata/receipt or pool mismatch "
                   f"{len(selected)}/{len(expected)}")
    legacy.require(len(selected) == (512 if state[2] else 0), f"{label}: missing candidates")
    return {"case": label, "catalogue": len(books), "visible": len(visible),
            "rows": len(selected), "hidden": len(hidden), "level": state[3],
            "valid": state[2], "snapshot_and_oracle_ms": snapshot_ms,
            "bridge_roundtrip_ms": replay_ms, "index_build_ns": timing[0],
            "select_ns": timing[1], "index_bytes": timing[2],
            "sha256": hashlib.sha256(json.dumps(selected, ensure_ascii=False).encode()).hexdigest()}


def main():
    legacy.check_guard()
    legacy.require(BIN.is_file(), "missing pinned Rust bridge")
    OUT.mkdir(parents=True, exist_ok=True)
    cases, _, _ = legacy.authority_cases()
    evidence = []
    for case in cases:
        row = compare(case)
        evidence.append(row)
        (OUT/"rank-parity.json").write_text(json.dumps(evidence, indent=2)+"\n")
        print("HOME_RANK_PG_CASE", json.dumps(row), flush=True)
    legacy.require(len(evidence) == 14, "missing cases")
    print("HOME_RANK_PG_PASS 14 exact complete-pool and visibility cases", flush=True)


if __name__ == "__main__":
    main()
