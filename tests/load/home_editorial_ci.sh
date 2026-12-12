#!/usr/bin/env bash
# Existing k6 HTTP workflow only; never use the public site or a live database.
set -euo pipefail
[[ "$GITHUB_ACTIONS" == true && "$GITHUB_EVENT_NAME" == pull_request &&
   "$GITHUB_REPOSITORY" == calex794/tor && "$GITHUB_HEAD_REF" == i/tor-home-load-01 &&
   "$PGHOST" == 127.0.0.1 && "${PGPORT:-5432}" == 5432 &&
   "$PGDATABASE" == postgres && "$PGUSER" == postgres &&
   "$PGPASSWORD" == tor-load-ci-superuser &&
   "$TEST_DATABASE_URL" == postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci &&
   "$MIGRATOR_URL" == postgresql://tor_migrator:tor-load-ci-migrate@127.0.0.1:5432/tor_ci ]] ||
  { echo 'Refusing non-isolated home load test' >&2; exit 1; }
[[ "$(psql -X -qAt -v ON_ERROR_STOP=1 "$TEST_DATABASE_URL" \
  -c 'SELECT current_database(),current_user')" == 'tor_ci|tor_app' ]] || exit 1

out="$RUNNER_TEMP/tor-load/home-editorial"
mkdir -p "$out"
git rev-parse HEAD > "$out/commit.txt"
nproc > "$out/cpu-count.txt"
free -h > "$out/memory.txt"
k6 version > "$out/k6-version.txt"
psql -X -qAt -v ON_ERROR_STOP=1 "$TEST_DATABASE_URL" \
  -f tests/load/home_editorial_seed.sql > "$out/seed.txt"
psql -X -qAt -v ON_ERROR_STOP=1 "$MIGRATOR_URL" -c \
  'ANALYZE editorial_campaigns; ANALYZE users; ANALYZE sessions; ANALYZE rec_preference_accounts; ANALYZE rec_book_preferences;'
psql -X -qAt -v ON_ERROR_STOP=1 "$TEST_DATABASE_URL" -c \
  "SELECT count(*) FROM books; SELECT count(*) FROM editorial_campaigns WHERE slot='home_promo_strip' AND status='active'; SELECT count(DISTINCT book_id) FROM editorial_campaigns WHERE slot='home_promo_strip' AND status='active';" \
  > "$out/fixture-counts.txt"

server_pid=''
monitors=()
cleanup() {
  for pid in "${monitors[@]}"; do kill "$pid" 2>/dev/null || true; done
  if [[ -n "$server_pid" ]]; then kill "$server_pid" 2>/dev/null || true; fi
}
trap cleanup EXIT
DATABASE_URL="$TEST_DATABASE_URL" TOR_LISTEN_ADDR=127.0.0.1:3097 \
 TOR_PUBLIC_ORIGIN=http://127.0.0.1:3097 TOR_AUTH_ENABLED=1 \
 TOR_PAID_CHECKOUT_ENABLED=0 TOR_EDITORIAL_PROMOTION_ENABLED=1 \
 ./target/release/tor-web > "$RUNNER_TEMP/tor-home-editorial-server.log" 2>&1 &
server_pid="$!"
ready=0
for _ in $(seq 1 60); do
  if curl -fsS --max-time 2 http://127.0.0.1:3097/readyz >/dev/null 2>&1; then ready=1; break; fi
  if ! kill -0 "$server_pid" 2>/dev/null; then break; fi
  sleep 1
done
[[ "$ready" == 1 ]] || { echo 'Home load server did not become ready'; exit 1; }
pidstat -h -u -r -d -C 'tor-web|k6|postgres' 1 > "$out/pidstat.txt" 2>&1 &
monitors+=("$!")
vmstat 1 > "$out/vmstat.txt" 2>&1 &
monitors+=("$!")
(
  while kill -0 "$server_pid" 2>/dev/null; do
    printf '%s\t' "$(date -u +%FT%TZ)"
    psql -X -qAt -c "SELECT coalesce(state,'unknown')||'/'||
         coalesce(wait_event_type,'cpu-or-none')||'/'||
         coalesce(wait_event,'none')||':'||count(*)
      FROM pg_stat_activity WHERE datname='tor_ci' AND usename='tor_app'
      GROUP BY state,wait_event_type,wait_event ORDER BY 1" | tr '\n' ';'
    printf '\n'
    sleep 2
  done
) > "$out/pg-waits.tsv" 2>&1 &
monitors+=("$!")

printf 'mode\ttarget_rps\toutcome\n' > "$out/results.tsv"
printf 'mode\ttarget_rps\tevent\tutc\n' > "$out/stages.tsv"
run_profile() {
  local mode="$1" rate="$2" result
  printf '%s\t%s\tstart\t%s\n' "$mode" "$rate" "$(date -u +%FT%T.%3NZ)" >> "$out/stages.tsv"
  if HOME_LOAD_MODE="$mode" HOME_LOAD_RATE="$rate" k6 run \
    --summary-export "$out/summary-$mode-$rate.json" tests/load/home_editorial.js \
    2>&1 | tee "$out/k6-$mode-$rate.log"; then
    result=PASS
  else
    result=FAIL
  fi
  printf '%s\t%s\tfinish\t%s\n' "$mode" "$rate" "$(date -u +%FT%T.%3NZ)" >> "$out/stages.tsv"
  printf '%s\t%s\t%s\n' "$mode" "$rate" "$result" >> "$out/results.tsv"
  [[ "$result" == PASS ]]
}
# Fail if the fixture and HTTP authority contract don't hold without load.
run_profile control 25
# Retain every high-load failure as evidence; never retry away a failed stage.
for rate in 25 100 250 500; do run_profile steady "$rate" || true; done
run_profile burst 1000 || true
# k6 FAIL may be a genuine capacity limit OR harness/runtime error.
# A missing summary must not be interpreted as measured capacity.
python3 - "$out" <<'PY'
import json
import sys
from pathlib import Path
root = Path(sys.argv[1])
rows = []
for line in (root / "results.tsv").read_text().splitlines()[1:]:
    mode, rate, verdict = line.split("\t")
    file = root / f"summary-{mode}-{rate}.json"
    row = {"mode": mode, "target_rps": int(rate) if mode != "control" else None,
           "k6_result": verdict, "measured": False}
    if file.exists():
        metrics = json.loads(file.read_text()).get("metrics", {})
        def count(name):
            value = metrics.get(name)
            if value is None:
                return None
            return value.get("count", value.get("values", {}).get("count"))
        def q(name, key):
            value = metrics.get(name, {})
            return value.get(key, value.get("values", {}).get(key))
        for name in ("home_attempts", "home_complete", "home_missing_strip",
                     "home_incomplete_strip", "home_acl_or_duplicate_error",
                     "home_http_or_cache_error", "home_guest_requests",
                     "home_member_requests", "dropped_iterations"):
            row[name] = count(name)
        for key in ("med", "p(95)", "p(99)"):
            for name in ("http_req_duration", "home_guest_ms", "home_member_ms", "home_complete_ms"):
                row[name + "_" + key] = q(name, key)
        row["actual_http_rps"] = q("http_reqs", "rate")
        row["measured"] = isinstance(row["home_attempts"], (int, float)) and row["home_attempts"] > 0
    rows.append(row)
(root / "home-evidence.json").write_text(json.dumps(rows, indent=2) + "\n")
if len(rows) != 6 or not all(r["measured"] for r in rows):
    raise SystemExit("missing measured homepage stages")
if any(r["home_acl_or_duplicate_error"] != 0 for r in rows):
    raise SystemExit("homepage authority or duplicate violation")
PY
{
  echo '## TOR-HOME-LOAD-01: actual homepage SSR, 100k fixture'
  echo '| Mode | Target arrivals/s | k6 result |'
  echo '|---|---:|---|'
  awk -F '\t' 'NR>1 {printf "| %s | %s | %s |\n",$1,$2,$3}' "$out/results.tsv"
  echo
  echo '500 distinct synthetic member sessions and guest requests; 10k active campaigns, 3k distinct books.'
  echo 'HTTP 200 without its full authorized promotional strip is not success.'
  echo 'Burst is 1000 scheduled arrivals over one second, not 1000 verified simultaneous requests.'
  echo 'See home-editorial/home-evidence.json for delivery, dropped arrivals and latency.'
  echo 'Existing release binary, default three PG connections; no live data, JS browser or CDN.'
} >> "$GITHUB_STEP_SUMMARY"
git diff --exit-code
