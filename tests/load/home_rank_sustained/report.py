"""Report actual delivered pages, candidate path outcomes, refreshes and RSS."""
import json
import math
import statistics
import sys
from collections import Counter, defaultdict
from pathlib import Path

root = Path(sys.argv[1])
scale = int(sys.argv[2])
flow = (root / "flow-mode.txt").read_text().strip()
assert flow in ("on", "off")
plan = (root / "plan-mode.txt").read_text().strip()
assert plan == "auto"


def flow_snapshot(path):
    proofs, opportunities = map(int, path.read_text().strip().split("\t"))
    return {"proof_rows": proofs, "opportunities": opportunities}


def trace_summary(log):
    values = defaultdict(list)
    terminal = Counter()
    active = defaultdict(list)
    for line in log:
        if not line.startswith("HOME_M2_TRACE "):
            continue
        _, scope, cohort, end, elapsed, *fields = line.split()
        stage = end.removeprefix("end=")
        terminal[(scope, cohort, stage)] += 1
        active[(scope, cohort, stage)].append(int(elapsed.split("=")[1]))
        for field in fields:
            step, us = field.split("=")
            values[(scope, cohort, step)].append(int(us))
    def summarize(data):
        result = {}
        for key, times in data.items():
            ordered = sorted(times)
            result["/".join(key)] = {
                "n": len(times), "median_ms": statistics.median(times) / 1000,
                "p95_ms": ordered[math.ceil(0.95 * len(times)) - 1] / 1000,
            }
        return result
    return {"completed_stages": summarize(values),
            "terminal_stages": {"/".join(key): n for key, n in terminal.items()},
            "active_at_exit": summarize(active)}


rows = []
pool = (root / "pool-mode.txt").read_text().strip()
workload = (root / "workload.txt").read_text().strip()
assert pool in ("shared", "split") and workload in ("steady", "mixed")
phases = ("m2-" + workload + "-1",)
for name in phases:
    path = root / name
    metrics = json.loads((path / "summary.json").read_text())["metrics"]

    def get(metric, field="count"):
        values = metrics.get(metric, {})
        return values.get(field, values.get("values", {}).get(field))

    log = (path / "interval.log").read_text().splitlines()
    writes = ((path / "writes.tsv").read_text().splitlines()
              if (path / "writes.tsv").exists() else [])
    rss = [int(line.split("\t")[1]) for line in
           (path / "rss-kib.tsv").read_text().splitlines()
           if len(line.split("\t")) == 2 and line.split("\t")[1].isdigit()]
    attempts = get("home_attempts")
    complete = get("home_complete")
    hit = sum(line == "HOME_RANK_LOAD_PATH hit" for line in log)
    fallback = sum(line == "HOME_RANK_LOAD_PATH fallback" for line in log)
    rejected = sum(line == "HOME_RANK_LOAD_PATH rejected" for line in log)
    cold = (path / "cold-refresh.log").read_text().splitlines()
    refresh = [line for line in log if line.startswith("HOME_RANK_LOAD_REFRESH ")]
    row = {
        "books": scale, "flow": flow, "plan": plan, "phase": name,
        "variant": name.split("-")[0], "trace": trace_summary(log),
        "pool": pool, "workload": workload,
        "mode_evidence": (path / "variant.txt").read_text().strip(),
        "pg_wait_samples": len((path / "pg-waits.tsv").read_text().splitlines()),
        "k6": (path / "result.txt").read_text().strip(),
        "flow_before_start": flow_snapshot(path / "flow-before-start.tsv"),
        "flow_after_warm": flow_snapshot(path / "flow-after-warm.tsv"),
        "flow_after_stop": flow_snapshot(path / "flow-after-stop.tsv"),
        "proof_attributes": get("home_proof_attributes"),
        "responses_with_proof": get("home_responses_with_proof"),
        "guest_requests": get("home_guest_requests"),
        "member_requests": get("home_member_requests"),
        "guest_rec_errors": get("home_guest_rec_oracle_error"),
        "member_rec_errors": get("home_member_rec_oracle_error"),
        "guest_missing_strip": get("home_guest_missing_strip"),
        "member_missing_strip": get("home_member_missing_strip"),
        "guest_p95_ms": get("home_guest_ms", "p(95)"),
        "member_p95_ms": get("home_member_ms", "p(95)"),
        "attempts": attempts, "complete": complete,
        "dropped": get("dropped_iterations") or 0,
        "guest_complete": get("home_guest_complete"),
        "member_complete": get("home_member_complete"),
        "acl_errors": get("home_acl_or_duplicate_error"),
        "release_errors": get("home_release_oracle_error"),
        "rec_errors": get("home_rec_oracle_error"),
        "http_errors": get("home_http_or_cache_error"),
        "p95_ms": get("http_req_duration", "p(95)"),
        "p99_ms": get("http_req_duration", "p(99)"),
        "complete_rps": get("home_complete", "rate"),
        "ranked_rows_returned": hit, "fallback_started": fallback,
        "fallback_rejected": rejected,
        "cold_refresh_ok": sum("REFRESH ok " in line for line in cold),
        "cold_capture_evidence": cold,
        "capture_evidence": [line for line in log if line.startswith("HOME_RANK_CAPTURE_")],
        "refresh_ok": sum("REFRESH ok " in line for line in refresh),
        "refresh_error": sum("REFRESH error " in line for line in refresh),
        "rss_peak_mib": max(rss, default=0) / 1024,
        "metadata_commits": sum(line.startswith("metadata\t") for line in writes),
        "relevant_commits": sum(line.startswith("relevant\t") for line in writes),
    }
    # Path counters describe the actual candidate lookup, not completed pages:
    # a request may be cancelled before the lookup returns or during fallback.
    outcomes = hit + fallback + rejected
    row["path_hit_fraction"] = hit / outcomes if outcomes else None
    row["flow_opportunities_delta_including_warmup_and_drain"] = (
        row["flow_after_stop"]["opportunities"] - row["flow_before_start"]["opportunities"]
    )
    row["flow_proof_rows_net_delta_including_warmup_and_drain"] = (
        row["flow_after_stop"]["proof_rows"] - row["flow_before_start"]["proof_rows"]
    )
    rows.append(row)
    print("HOME_RANK_SUSTAINED", json.dumps(row), flush=True)
(root / "results.json").write_text(json.dumps(rows, indent=2) + "\n")
# Fresh workload, including all losses and proof-capacity saturation.
assert len(rows) == 1
row = rows[0]
path = root / row["phase"]
server = (path / "server.log").read_text().splitlines()
batch = []
for line in server:
    if line.startswith("HOME_FLOW_BATCH "):
        _, phase, *fields = line.split()
        batch.append({"phase": phase, **{k: int(v) for k, v in (f.split("=") for f in fields)}})
(root / "flow-batches.json").write_text(json.dumps(batch, indent=2) + "\n")
finals = [x for x in batch if x["phase"] == "final"]
assert len(finals) == 1, "missing final worker accounting"
c = finals[0]
live = int((path / "live-after-stop.txt").read_text().strip())
offered = c["queued"] + c["dropped"]
reason_total = sum(c[k] for k in ("capacity", "timeout", "unavailable", "gate_closed", "short_ack"))
row.update(flow_counters=c, live_proofs=live, cap=100000,
           persisted_per_offered=c["persisted"]/offered if offered else None,
           unprocessed_queued=c["queued"]-c["submitted"],
           worker_loss_reasons=reason_total)
(root / "results.json").write_text(json.dumps(rows, indent=2) + "\n")
print("HOME_FLOW_POOL_RESULT", json.dumps(row), flush=True)
assert row["flow_before_start"] == {"proof_rows": 0, "opportunities": 0}
assert row["flow_after_stop"]["proof_rows"] == live
assert row["flow_after_stop"]["opportunities"] > 0 and c["submitted"] > 0
assert row["mode_evidence"] == "HOME_M2_SELECTED m2"
assert row["cold_refresh_ok"] > 0 and row["trace"]["terminal_stages"] and row["pg_wait_samples"]
assert c["persisted"] <= c["submitted"] <= c["queued"]
assert c["submitted"] - c["persisted"] == reason_total
assert 0 <= live <= 100000
print("HOME_FLOW_POOL_ACCOUNTING_VERIFIED", pool, workload, flush=True)
# No weakened acceptance. High HTTP RPS with lost observation coverage is not PASS.
assert row["k6"] == "PASS"
assert row["attempts"] and row["complete"] == row["attempts"] and row["dropped"] == 0
assert all(row[k] == 0 for k in ("acl_errors", "release_errors", "rec_errors", "http_errors"))
assert c["dropped"] == c["failed"] == reason_total == row["unprocessed_queued"] == 0
if workload == "mixed":
    assert row["metadata_commits"] >= 20 and row["relevant_commits"] >= 4
