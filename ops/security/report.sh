#!/usr/bin/env bash
# Offline summaries. The two log schemas are never combined.
set -euo pipefail
umask 077
[[ $# == 4 || ( $# == 5 && $5 == --scheduled ) ]] || exit 2
bin=$1
logs=$2
output=$3
db=$4
schedule=${5:-}
[[ -d "$output" ]] || exit 2
exec 9>"$output/.report.lock"
flock -n 9 || exit 2
stage=$(mktemp -d "$output/.report.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
now=$(date +%s)
end=$(date -u -d "@$now" +%Y-%m-%dT%H:%M:%SZ)
result=0
daily_inputs=refreshed

produce() {
    local command=$1 stem=$2 period=$3 unit=$4 length=$5 depth=31
    local i plain zipped status=0
    local target="$output/$period-$command.json"
    local -a args=( "$command" "$unit" "$length" --at "$end" --json )
    if [[ $schedule == --scheduled ]]; then
        # The supplied logrotate example rotates daily. Manual replay keeps
        # all 31 rotations. Avoid reading a week of archives every 15 min.
        depth=$6
    fi
    if [[ $command == report ]]; then
        args+=( --db "$db" )
    fi
    # Explicit, oldest-first rotation order. Refuse ambiguous copies rather
    # than double-counting them. Coverage only refers to supplied logs.
    for ((i=depth; i>=1; i--)); do
        plain="$logs/$stem.$i"
        zipped="$plain.gz"
        if [[ -f "$plain" && -f "$zipped" ]]; then
            printf '%s\n' "TOR_SECURITY_REPORT_AMBIGUOUS_ROTATION $command" >&2
            result=2
            if [[ $period == daily ]]; then daily_inputs=failed; fi
            return
        elif [[ -f "$plain" ]]; then
            args+=( --previous "$plain" )
        elif [[ -f "$zipped" ]]; then
            args+=( --previous "$zipped" )
        fi
    done
    args+=( --file "$logs/$stem" )
    if "$bin" "${args[@]}" >"$stage/$period-$command.json" 2>/dev/null; then
        status=0
    else
        status=$?
    fi
    if (( status <= 1 )) && [[ -s "$stage/$period-$command.json" ]]; then
        mv -fT -- "$stage/$period-$command.json" "$target"
        if (( status == 1 )); then
            printf '%s\n' "TOR_SECURITY_REPORT_WARN $period $command" >&2
        fi
    else
        printf '%s\n' "TOR_SECURITY_REPORT_FAILED $period $command" >&2
        status=2
        if [[ $period == daily ]]; then daily_inputs=failed; fi
    fi
    if (( status > result )); then result=$status; fi
}

pair() {
    produce report tor-security.log "$@"
    produce edge tor-edge.log "$@"
}
pair 15min --minutes 15 1
pair hourly --hours 1 1
# Cache daily inputs together. After a partial failure, the next scheduled
# run must refresh BOTH sides with one --at, even if one file already exists.
daily_cached() {
    [[ $schedule == --scheduled && -s $output/daily-edge.json &&
       -s $output/daily-report.json && -s $output/daily-pair.json ]] || return 1
    python3 -I - "$output/daily-pair.json" "$now" <<'PYCACHE'
from datetime import datetime, timezone
import json
import sys

try:
    with open(sys.argv[1], "rb") as stream:
        pair = json.loads(stream.read(65536))
    now = datetime.fromtimestamp(int(sys.argv[2]), timezone.utc)
    end = datetime.fromisoformat(pair["edge"]["to_utc"])
    valid = (pair["schema"] == "tor.security_log_pair.v1"
             and pair["state"] in ("matched_observed_aggregates", "partial_or_different")
             and pair["security"]["to_utc"] == pair["edge"]["to_utc"]
             and int(end.timestamp()) // 3600 == int(now.timestamp()) // 3600 and end <= now)
except (OSError, ValueError, KeyError, TypeError):
    valid = False
sys.exit(0 if valid else 1)
PYCACHE
}
if daily_cached; then
    daily_inputs=cached
else
    pair daily --hours 24 1
fi
# Compare only the two daily summaries, never add their overlapping totals.
# Keep the independent reports even when one side has failed or is stale.
if python3 -I - "$output" "$stage/daily-pair.json" "$end" "$daily_inputs" <<'PYPAIR'
from datetime import datetime, timedelta
import json
from pathlib import Path
import sys

root, dest, generated = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
inputs = sys.argv[4]
now = datetime.fromisoformat(generated.replace("Z", "+00:00"))
report = {
    "schema": "tor.security_log_pair.v1",
    "generated_at": generated,
    "inputs": inputs,
    "state": "unavailable",
    "note": ("Matching aggregates do not prove complete logs. Empty minutes may "
             "be idle. A missing earlier observation is not proof of data loss. "
             "Never add overlapping EDGE and SECURITY request counts."),
}

def read(name, schema):
    path = root / name
    with path.open("rb") as stream:
        raw = stream.read(8 * 1024 * 1024 + 1)
    if len(raw) > 8 * 1024 * 1024:
        raise ValueError("report size")
    data = json.loads(raw)
    if data["schema"] != schema or data["minutes"] != 1440:
        raise ValueError("report schema")
    return data

def count(n):
    if type(n) is not int or n < 0:
        raise ValueError("counter")
    return n

def side(data):
    c = data["coverage"]
    start = datetime.fromisoformat(c["from_utc"].replace("Z", "+00:00"))
    end = datetime.fromisoformat(c["to_utc"].replace("Z", "+00:00"))
    if (start.utcoffset() != timedelta(0) or end.utcoffset() != timedelta(0)
            or end - start != timedelta(days=1) or end > now or int(end.timestamp()) // 3600 != int(now.timestamp()) // 3600
            or (inputs == "refreshed" and end != now)):
        raise ValueError("invalid daily window")
    if (type(c["observed_before_start"]) is not bool
            or type(c["input_truncated_by_report"]) is not bool
            or not isinstance(c["empty_full_minutes_utc"], list)):
        raise ValueError("coverage")
    statuses = data["statuses"]
    if (not isinstance(statuses, dict)
            or any(len(code) != 3 or not code.isascii() or not code.isdigit()
                   or not 100 <= int(code) <= 599 for code in statuses)
            or sum(count(n) for n in statuses.values()) != data["requests"]):
        raise ValueError("status totals")
    return {
        "from_utc": start.isoformat(),
        "to_utc": end.isoformat(),
        "requests": count(data["requests"]),
        "invalid_lines": count(data["invalid_lines"]),
        "input_files": count(c["input_files"]),
        "observed_before_start": c["observed_before_start"],
        "input_truncated_by_report": c["input_truncated_by_report"],
        "empty_minutes": len(c["empty_full_minutes_utc"]),
    }

def minutes(data, window):
    rows = data["per_minute"]
    start = datetime.fromisoformat(window["from_utc"]).replace(second=0, microsecond=0)
    end = datetime.fromisoformat(window["to_utc"])
    by_minute = {}
    for row in rows:
        minute = datetime.fromisoformat(row["minute_utc"].replace("Z", "+00:00"))
        if (minute.utcoffset() != timedelta(0) or minute.second or minute.microsecond
                or not start <= minute <= end or minute.isoformat() in by_minute):
            raise ValueError("invalid minute")
        by_minute[minute.isoformat()] = count(row["requests"])
    if sum(by_minute.values()) != data["requests"]:
        raise ValueError("minute totals")
    return by_minute

try:
    if inputs == "failed":
        raise ValueError("daily refresh failed")
    edge = read("daily-edge.json", "tor.edge_report.v2")
    security = read("daily-report.json", "tor.security_intelligence.v1")
    a, b = side(edge), side(security)
    report.update(edge=a, security=b)
    if (a["from_utc"], a["to_utc"]) != (b["from_utc"], b["to_utc"]):
        report["state"] = "different_windows"
    else:
        left, right = minutes(edge, a), minutes(security, b)
        differences = [(m, left.get(m, 0) - right.get(m, 0))
                       for m in sorted(left.keys() | right.keys())
                       if left.get(m, 0) != right.get(m, 0)]
        codes = set(edge["statuses"]) | set(security["statuses"])
        status_delta = {code: count(edge["statuses"].get(code, 0))
                              - count(security["statuses"].get(code, 0))
                        for code in sorted(codes)}
        status_delta = {code: n for code, n in status_delta.items() if n}
        report.update(
            state="matched_observed_aggregates",
            edge_minus_security=a["requests"] - b["requests"],
            status_delta=status_delta,
            different_minutes=len(differences),
            first_different_minute=differences[0][0] if differences else None,
            last_different_minute=differences[-1][0] if differences else None,
            edge_excess=sum(max(n, 0) for _, n in differences),
            security_excess=sum(max(-n, 0) for _, n in differences),
        )
        if (differences or status_delta or report["edge_minus_security"]
                or a["invalid_lines"] or b["invalid_lines"]
                or not a["observed_before_start"] or not b["observed_before_start"]
                or a["input_truncated_by_report"] or b["input_truncated_by_report"]):
            report["state"] = "partial_or_different"
except (OSError, ValueError, KeyError, TypeError, AttributeError):
    report["state"] = "unavailable"
with dest.open("x", encoding="utf-8") as out:
    json.dump(report, out, sort_keys=True, indent=2)
    out.write("\n")
PYPAIR
then
    mv -fT -- "$stage/daily-pair.json" "$output/daily-pair.json"
else
    printf '%s\n' "TOR_SECURITY_REPORT_PAIR_FAILED" >&2
    result=2
fi
# Cache a weekly pair only when both sides describe the same six-hour
# refresh bucket. One missing, unreadable or outdated side refreshes both.
weekly_cached() {
    [[ $schedule == --scheduled ]] || return 1
    python3 -I - "$output" "$now" <<'PYWEEK'
from datetime import datetime, timedelta, timezone
import json
from pathlib import Path
import sys

try:
    root = Path(sys.argv[1])
    now = datetime.fromtimestamp(int(sys.argv[2]), timezone.utc)
    windows = []
    for kind, schema in (("report", "tor.security_intelligence.v1"),
                         ("edge", "tor.edge_report.v2")):
        with (root / ("weekly-" + kind + ".json")).open("rb") as stream:
            raw = stream.read(8 * 1024 * 1024 + 1)
        if len(raw) > 8 * 1024 * 1024:
            raise ValueError("report size")
        value = json.loads(raw)
        if value["schema"] != schema or value["minutes"] != 10080:
            raise ValueError("report schema")
        start = datetime.fromisoformat(value["coverage"]["from_utc"])
        end = datetime.fromisoformat(value["coverage"]["to_utc"])
        if (start.utcoffset() != timedelta(0) or end.utcoffset() != timedelta(0)
                or end - start != timedelta(days=7) or end > now
                or int(end.timestamp()) // 21600 != int(now.timestamp()) // 21600):
            raise ValueError("weekly window")
        windows.append((start, end))
    valid = windows[0] == windows[1]
except (OSError, ValueError, KeyError, TypeError):
    valid = False
sys.exit(0 if valid else 1)
PYWEEK
}
if ! weekly_cached; then
    pair weekly --hours 168 7
fi
exit "$result"
