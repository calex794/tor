"""Report actual delivered pages, candidate path outcomes, refreshes and RSS."""
import json
import sys
from pathlib import Path

root = Path(sys.argv[1])
scale = int(sys.argv[2])
flow = (root / "flow-mode.txt").read_text().strip()
assert flow == "off"
plan = (root / "plan-mode.txt").read_text().strip()
assert plan in ("auto", "force_custom_plan", "force_generic_plan")


def flow_snapshot(path):
    proofs, opportunities = map(int, path.read_text().strip().split("\t"))
    return {"proof_rows": proofs, "opportunities": opportunities}


rows = []
for name in ("sql-control", "ranked-warm", "guest-steady", "member-steady",
             "ranked-steady", "ranked-mixed"):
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
# Prove the intervention actually worked before interpreting any HTTP numbers.
# A broken baseline collector is not an enabled control.
if flow == "on":
    assert rows[1]["proof_attributes"] > 0, rows[1]
    assert rows[1]["flow_opportunities_delta_including_warmup_and_drain"] > 0, rows[1]
else:
    for row in rows:
        assert row["proof_attributes"] == 0 and row["responses_with_proof"] == 0, row
        assert all(row[field] == {"proof_rows": 0, "opportunities": 0} for field in
                   ("flow_before_start", "flow_after_warm", "flow_after_stop")), row
print("HOME_FLOW_INTERVENTION_VERIFIED", flow, scale, flush=True)
assert rows[2]["guest_requests"] > 0 and rows[2]["member_requests"] == 0, rows[2]
assert rows[3]["member_requests"] > 0 and rows[3]["guest_requests"] == 0, rows[3]
print("HOME_PLAN_COHORTS_VERIFIED", plan, scale, flush=True)
probe = json.loads((root / "plans" / "results.json").read_text())
print("HOME_PLAN_PROBES", json.dumps(probe), flush=True)
# Plan errors/timeouts are diagnostic evidence, not a successful intervention.
assert len(probe) == 8 and all(row["ok"] for row in probe), probe

# The disabled arm is evidence only, not a production acceptance candidate.
# Preserve all original HTTP thresholds and the same independent oracles.
for row in rows[1:]:
    assert row["attempts"] and row["rss_peak_mib"], row
    assert row["k6"] == "PASS", row
    assert row["complete"] == row["attempts"] and row["dropped"] == 0, row
    assert row["ranked_rows_returned"] > 0, row
    assert all(row[field] == 0 for field in
               ("acl_errors", "release_errors", "rec_errors", "http_errors")), row
# Require actual writes; a successful idle benchmark is not mixed acceptance.
# 60-second screening stage, not the five-minute release gate.
assert rows[-1]["metadata_commits"] >= 20 and rows[-1]["relevant_commits"] >= 4
