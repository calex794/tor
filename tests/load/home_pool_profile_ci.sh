#!/usr/bin/env bash
# Existing k6 HTTP workflow only; never use the public site or a live database.
set -euo pipefail
[[ "$GITHUB_ACTIONS" == true && "$GITHUB_EVENT_NAME" == pull_request &&
   "$GITHUB_REPOSITORY" == calex794/tor && "$GITHUB_HEAD_REF" == i/tor-home-pool-profile-01 &&
   "$PGHOST" == 127.0.0.1 && "${PGPORT:-5432}" == 5432 &&
   "$PGDATABASE" == postgres && "$PGUSER" == postgres &&
   "$PGPASSWORD" == tor-load-ci-superuser &&
   "$TEST_DATABASE_URL" == postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci &&
   "$MIGRATOR_URL" == postgresql://tor_migrator:tor-load-ci-migrate@127.0.0.1:5432/tor_ci ]] ||
  { echo 'Refusing non-isolated home load test' >&2; exit 1; }
[[ "$(psql -X -qAt -v ON_ERROR_STOP=1 "$TEST_DATABASE_URL" \
  -c 'SELECT current_database(),current_user')" == 'tor_ci|tor_app' ]] || exit 1

out="$RUNNER_TEMP/tor-load/home-pool-profile"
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
  if [[ -n "$server_pid" ]]; then
    kill "$server_pid" 2>/dev/null || true
    wait "$server_pid" 2>/dev/null || true
  fi
  for pid in "${monitors[@]}"; do wait "$pid" 2>/dev/null || true; done
  monitors=()
  server_pid=''
}

trap cleanup EXIT
start_server() {
  DATABASE_URL="$TEST_DATABASE_URL" TOR_LISTEN_ADDR=127.0.0.1:3097 \
   TOR_PUBLIC_ORIGIN=http://127.0.0.1:3097 TOR_AUTH_ENABLED=1 \
   TOR_PAID_CHECKOUT_ENABLED=0 TOR_EDITORIAL_PROMOTION_ENABLED=1 \
   TOR_CI_HOME_POOL_SIZE="$size" TOR_CI_HOME_PHASE_TIMING=1 \
   ./target/release/tor-web > "$RUNNER_TEMP/tor-home-pool-profile-server.log" 2>&1 &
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
  
  
}
run_profile() {
  local mode="$1" rate="$2" result
  printf '%s\t%s\tstart\t%s\n' "$mode" "$rate" "$(date -u +%FT%T.%3NZ)" >> "$out/stages.tsv"
  if HOME_PHASE_REQUIRED=1 HOME_LOAD_MODE="$mode" HOME_LOAD_RATE="$rate" k6 run \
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

root="$out"
for round in 1 2; do
  if [[ "$round" == 1 ]]; then order=(3 6 12); else order=(12 6 3); fi
  for size in "${order[@]}"; do
    out="$root/round-$round-pool-$size"
    mkdir -p "$out"
    printf 'mode\ttarget_rps\toutcome\n' > "$out/results.tsv"
    printf 'mode\ttarget_rps\tevent\tutc\n' > "$out/stages.tsv"
    start_server
    run_profile control 25
    for rate in 25 100 250; do run_profile steady "$rate" || true; done
    cleanup
  done
done

python3 - "$root" <<'PY'
import json
import sys
from pathlib import Path
root = Path(sys.argv[1])
rows = []
phase_names = ("latest","releases","rising","covers","render","public","promo","total")
for trial in sorted(root.glob("round-*-pool-*")):
    _, round_no, _, pool = trial.name.split("-")
    for line in (trial / "results.tsv").read_text().splitlines()[1:]:
        mode, rate, verdict = line.split("\t")
        row = {"round":int(round_no),"pool":int(pool),"mode":mode,
               "target_rps":int(rate) if mode != "control" else None,
               "k6_result":verdict,"measured":False}
        file = trial / f"summary-{mode}-{rate}.json"
        if file.exists():
            metrics=json.loads(file.read_text()).get("metrics",{})
            def get(name,key):
                m=metrics.get(name,{})
                return m.get(key,m.get("values",{}).get(key))
            for name in ("home_attempts","home_complete","home_missing_strip",
                         "home_incomplete_strip","home_acl_or_duplicate_error",
                         "home_http_or_cache_error","home_phase_missing","home_phase_samples",
                         "dropped_iterations"):
                row[name]=get(name,"count")
            row["http_rps"]=get("http_reqs","rate")
            row["http_p95_ms"]=get("http_req_duration","p(95)")
            row["http_p99_ms"]=get("http_req_duration","p(99)")
            row["phases"]={name:{q:get("home_phase_"+name+"_ms",q)
                                  for q in ("med","p(95)","p(99)")}
                           for name in phase_names}
            count=row["home_attempts"]
            row["measured"]=isinstance(count,(int,float)) and count>0
            row["complete_fraction"]=row["home_complete"]/count if row["measured"] and row["home_complete"] is not None else None
        rows.append(row)
(root/"pool-profile.json").write_text(json.dumps(rows,indent=2)+"\n")
for row in rows:
    print("HOME_POOL_PROFILE",json.dumps(row),flush=True)
if len(rows)!=24 or not all(row["measured"] for row in rows):
    raise SystemExit("missing measured pool stages")
if any(r["home_acl_or_duplicate_error"]!=0 or r["home_phase_missing"]!=0
       or r["home_phase_samples"]!=r["home_attempts"]-r["home_http_or_cache_error"]
       for r in rows):
    raise SystemExit("authority or phase evidence mismatch")
PY
git diff --exit-code
