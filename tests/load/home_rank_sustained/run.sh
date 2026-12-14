#!/usr/bin/env bash
# Diagnostic only: this branch, disposable PG18, loopback HTTP.
set -euo pipefail
[[ "$GITHUB_ACTIONS" == true && "$GITHUB_EVENT_NAME" == pull_request &&
   "$GITHUB_REPOSITORY" == calex794/tor &&
   "$GITHUB_HEAD_REF" == i/tor-home-flow-pool-01 &&
   "$PGHOST" == 127.0.0.1 && "$PGDATABASE" == postgres && "$PGUSER" == postgres &&
   "$TEST_DATABASE_URL" == postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci &&
   "$MIGRATOR_URL" == postgresql://tor_migrator:tor-load-ci-migrate@127.0.0.1:5432/tor_ci &&
   "$HOME_LOAD_BOOKS" == 1000000 && "$HOME_FLOW_MODE" == on &&
   ( "$HOME_FLOW_POOL" == shared || "$HOME_FLOW_POOL" == split ) &&
   ( "$HOME_FLOW_WORKLOAD" == steady || "$HOME_FLOW_WORKLOAD" == mixed ) ]] || exit 1
[[ "$(psql -X -qAt -v ON_ERROR_STOP=1 "$TEST_DATABASE_URL" \
  -c 'SELECT current_database(),current_user')" == 'tor_ci|tor_app' ]] || exit 1
dir=tests/load/home_rank_sustained
out="$RUNNER_TEMP/tor-home-rank-sustained"
mkdir -p "$out"
printf '%s\n' "$HOME_FLOW_MODE" > "$out/flow-mode.txt"
printf '%s\n' "$HOME_FLOW_POOL" > "$out/pool-mode.txt"
printf '%s\n' "$HOME_FLOW_WORKLOAD" > "$out/workload.txt"
flow_enabled=0
if [[ "$HOME_FLOW_MODE" == on ]]; then flow_enabled=1; fi
git rev-parse HEAD > "$out/commit.txt"
nproc > "$out/cpus.txt"
free -h > "$out/memory.txt"
k6 version > "$out/k6-version.txt"
app() { psql -X -qAt -v ON_ERROR_STOP=1 "$TEST_DATABASE_URL" "$@"; }
admin() { psql -X -qAt -v ON_ERROR_STOP=1 "$MIGRATOR_URL" "$@"; }

# Outside measured HTTP intervals. No deletes, no resets, no token contents.
flow_snapshot() {
  admin -F $'\t' -c 'SELECT (SELECT count(*) FROM flow_observation_proofs),
    (SELECT COALESCE(sum(opportunities),0) FROM flow_observation_hourly)'
}

app <<'SQL'
INSERT INTO books(id,source_identity,target_language,title,visibility,access_level)
SELECT n,'ci:load:book:'||n,'ru','Home rank book '||n,'public','basic'
FROM generate_series(1,100000) n;
SQL
app -f "$dir/seed.sql" 2>&1 | tee "$out/seed.log"
if [[ "$HOME_LOAD_BOOKS" == 1000000 ]]; then
  # Commit in batches; avoid a 900k-row transition buffer in one statement.
  for ((start=100001; start<=1000000; start+=100000)); do
    end=$((start+99999))
    if (( end > 1000000 )); then end=1000000; fi
    app -c "INSERT INTO books(id,source_identity,target_language,title,visibility,access_level)
      SELECT n,'ci:load:book:'||n,'ru','Home rank book '||n,'public','basic'
      FROM generate_series($start,$end) n;"
  done
fi
admin -c 'ANALYZE editorial_campaigns; ANALYZE users; ANALYZE sessions;
 ANALYZE rec_preference_accounts; ANALYZE rec_book_preferences; ANALYZE books;
 ANALYZE chapters; ANALYZE chapter_versions; ANALYZE chapter_publications;
 ANALYZE chapter_first_release_events; ANALYZE home_release_facts;'
[[ "$(app -c 'SELECT count(*) FROM books')" == "$HOME_LOAD_BOOKS" ]] || exit 1
export HOME_MIXED_ORACLE="$out/eligibility.json"
export HOME_RELEASE_ORACLE="$out/releases.json"
export HOME_REC_FEED_ORACLE="$out/rec.json"
app -f "$dir/eligibility.sql" > "$HOME_MIXED_ORACLE"
app -f "$dir/releases.sql" > "$HOME_RELEASE_ORACLE"
python3 "$dir/rec_oracle.py"

app -c 'SHOW plan_cache_mode' > "$out/plan-mode.txt"
[[ "$(cat "$out/plan-mode.txt")" == auto ]] || exit 1

server_pid=''
monitor_pid=''
writer_pid=''
wait_pid=''
stat_pid=''
cleanup() {
  for pid in "$writer_pid" "$monitor_pid" "$wait_pid" "$stat_pid" "$server_pid"; do
    if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; fi
  done
  for pid in "$writer_pid" "$monitor_pid" "$wait_pid" "$stat_pid" "$server_pid"; do
    if [[ -n "$pid" ]]; then wait "$pid" 2>/dev/null || true; fi
  done
  writer_pid=''
  monitor_pid=''
  wait_pid=''
  stat_pid=''
  server_pid=''
}
trap cleanup EXIT

start_server() {
  local ranked="$1"
  DATABASE_URL="$TEST_DATABASE_URL" TOR_LISTEN_ADDR=127.0.0.1:3097 \
    TOR_PUBLIC_ORIGIN=http://127.0.0.1:3097 TOR_AUTH_ENABLED=1 \
    TOR_PAID_CHECKOUT_ENABLED=0 TOR_EDITORIAL_PROMOTION_ENABLED=1 \
    TOR_CI_HOME_RANK_SUSTAINED="$ranked" TOR_FLOW_OBSERVATIONS_ENABLED="$flow_enabled" TOR_CI_HOME_HYDRATE_MODE="$variant" TOR_CI_FLOW_POOL="$HOME_FLOW_POOL" \
    ./target/release/tor-web > "$trial/server.log" 2>&1 &
  server_pid=$!
  for _ in $(seq 1 60); do
    if curl -fsS --max-time 2 http://127.0.0.1:3097/readyz >/dev/null 2>&1; then
      break
    fi
    kill -0 "$server_pid"
    sleep 1
  done
  curl -fsS --max-time 2 http://127.0.0.1:3097/readyz >/dev/null
  (
    while kill -0 "$server_pid" 2>/dev/null; do
      printf '%s\t' "$(date -u +%FT%T.%3NZ)"
      awk '/^VmRSS:/{print $2}' "/proc/$server_pid/status" || break
      sleep 1
    done
  ) > "$trial/rss-kib.tsv" &
  monitor_pid=$!
  # Cold acquisition is measured separately; sustained tests must not
  # confuse initial publication with steady serving. A failed warmup
  # remains evidence and does not turn a later failed stage into PASS.
  for _ in $(seq 1 12); do
    curl -sS --max-time 2 http://127.0.0.1:3097/ -o /dev/null || true
    if [[ "$ranked" == 0 ]] || grep -q '^HOME_RANK_LOAD_REFRESH ok ' "$trial/server.log"; then
      break
    fi
    sleep 1
  done
  grep -E '^HOME_RANK_(CAPTURE|LOAD_REFRESH)' "$trial/server.log" > "$trial/cold-refresh.log" || true
}

# One writer: visible title edits and relevant order-key edits of a held book.
# No change to oracle membership, campaign winner, release or REC ordering.
# Count successful commits and epoch movement, not intended write rates.
write_mix() {
  local stop=$((SECONDS+60)) i=0 before after
  while (( SECONDS < stop )); do
    i=$((i+1))
    before="$(app -c 'SELECT revision FROM home_rank_epoch WHERE singleton')"
    app -c "UPDATE books SET title='Home metadata $i' WHERE id=100;" >/dev/null
    after="$(app -c 'SELECT revision FROM home_rank_epoch WHERE singleton')"
    [[ "$before" == "$after" ]] || exit 1
    printf 'metadata\t%s\t%s\n' "$i" "$after"
    if (( i % 5 == 0 )); then
      before="$after"
      app -c "UPDATE books SET created_at=created_at+interval '1 second'
        WHERE id=4001 AND admin_hold;" >/dev/null
      after="$(app -c 'SELECT revision FROM home_rank_epoch WHERE singleton')"
      [[ "$after" == "$((before+1))" ]] || exit 1
      printf 'relevant\t%s\t%s\n' "$i" "$after"
    fi
    sleep 1
  done
}

# One measured workload per fresh DB; never reuse an exhausted proof ledger.
phase="m2-$HOME_FLOW_WORKLOAD-1"
trial="$out/$phase"
mkdir -p "$trial"
variant=m2; ranked=1; mode=steady; cohort=mixed; rate=100; seconds=60
flow_snapshot > "$trial/flow-before-start.tsv"
start_server "$ranked"
grep -Fx "HOME_M2_SELECTED $variant" "$trial/server.log" > "$trial/variant.txt"
grep -q '^HOME_RANK_LOAD_REFRESH ok ' "$trial/server.log"
grep -Fx "HOME_FLOW_WORKER_READY $HOME_FLOW_POOL" "$trial/server.log"
grep -E "^HOME_FLOW_POOL $HOME_FLOW_POOL .*total=3$" "$trial/server.log"
flow_snapshot > "$trial/flow-after-warm.tsv"
offset="$(wc -l < "$trial/server.log")"

# Same lightweight resource probes for both variants, no SQL/token logging.
pidstat -u -r -p "$server_pid" 1 > "$trial/pidstat.txt" 2>&1 &
stat_pid=$!
(
  while kill -0 "$server_pid" 2>/dev/null; do
    psql -X -qAt -F $'\t' -v ON_ERROR_STOP=1 -d tor_ci -c "
      SELECT extract(epoch FROM clock_timestamp())::bigint,
             coalesce(state,'none'),coalesce(wait_event_type,'CPU_or_running'),
             coalesce(wait_event,'none'),count(*)
      FROM pg_stat_activity WHERE datname='tor_ci' AND usename='tor_app'
      GROUP BY state,wait_event_type,wait_event" || break
    sleep 1
  done
) > "$trial/pg-waits.tsv" 2> "$trial/pg-waits.err" &
wait_pid=$!
if [[ "$HOME_FLOW_WORKLOAD" == mixed ]]; then
  write_mix > "$trial/writes.tsv" 2> "$trial/writer-errors.log" &
  writer_pid=$!
fi
result=PASS
HOME_COHORT="$cohort" HOME_LOAD_MODE="$mode" HOME_LOAD_RATE="$rate" HOME_LOAD_SECONDS="$seconds" \
  k6 run --summary-export "$trial/summary.json" "$dir/home.js" \
  2>&1 | tee "$trial/k6.log" || result=FAIL
if [[ -n "$writer_pid" ]]; then
  wait "$writer_pid" || result=FAIL
  writer_pid=''
fi
tail -n "+$((offset+1))" "$trial/server.log" > "$trial/interval.log"
printf '%s\n' "$result" > "$trial/result.txt"
cleanup
flow_snapshot > "$trial/flow-after-stop.tsv"
app -c 'SELECT live_proofs FROM flow_observation_state WHERE singleton' > "$trial/live-after-stop.txt"
python3 "$dir/report.py" "$out" "$HOME_LOAD_BOOKS"
git diff --exit-code
