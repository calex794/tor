"""Report actual delivered pages, candidate path outcomes, refreshes and RSS."""
import json
import sys
from pathlib import Path

root = Path(sys.argv[1])
scale = int(sys.argv[2])
rows = []
for name in ("sql-control", "ranked-warm", "ranked-steady", "ranked-mixed"):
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
        "books": scale, "phase": name, "k6": (path / "result.txt").read_text().strip(),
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
    rows.append(row)
    print("HOME_RANK_SUSTAINED", json.dumps(row), flush=True)
(root / "results.json").write_text(json.dumps(rows, indent=2) + "\n")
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
