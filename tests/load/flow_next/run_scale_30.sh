#!/usr/bin/env bash
# Keep target, role and dataset disposable; never address deployed TOR.
set -euo pipefail
export TOR_SCALE_FIXTURE_ACK=synthetic-only
base=http://127.0.0.1:3089
[[ "${TOR_SCALE_ORIGIN:-}" == "$base" ]] || exit 2
root="${RUNNER_TEMP:?}/tor-flow-scale-30"
mkdir -p "$root"
[[ "${GITHUB_ACTIONS:-}" == true && "${TEST_DATABASE_URL:-}" =~ ^postgresql://tor_app:[a-zA-Z0-9._-]+@127\.0\.0\.1:5432/tor_ci$ ]] || exit 2
pid='' meter=''
stop_server() {
  if [[ -n "$meter" ]]; then kill "$meter" 2>/dev/null || true; wait "$meter" 2>/dev/null || true; meter=''; fi
  if [[ -n "$pid" ]]; then kill -TERM "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; pid=''; fi
}
trap stop_server EXIT
psql_app() { local url="$1"; shift; psql -X -qAt -v ON_ERROR_STOP=1 "$url" "$@"; }
snapshot() {
  psql_app "$1" -c "SELECT json_build_object('at',clock_timestamp(),'wal',pg_current_wal_insert_lsn()::text,'live',sum(live_cards),'pending',sum(pending_receipts),'largest_shard',max(live_cards),'page_bytes',pg_total_relation_size('flow_engine_pages'),'receipt_bytes',pg_total_relation_size('flow_engine_receipts'),'cohort_bytes',pg_total_relation_size('flow_engine_shadow_hourly')) FROM flow_engine_capacity"
}
start_server() {
  local url="$1" mode="$2" log="$3" enabled=0 key=''
  if [[ "$mode" == compact ]]; then
    enabled=1
    key="1:$(node -e 'process.stdout.write(require("node:crypto").randomBytes(32).toString("base64url"))')"
  fi
  TOR_FLOW_SCALE_BUDGET_CONTROL="${7:-0}" TOR_FLOW_HEARTBEAT_SHADOW_ENABLED="${6:-0}" TOR_CI_PERF02_POOL_TIMING="${5:-0}" TOR_FLOW_SCALE_DIAGNOSTIC_LOG="${4:-0}" TOR_FLOW_COMPACT_SHADOW_ENABLED="$enabled" TOR_FLOW_COMPACT_ACTIVE_KEY="$key" \
    TOR_AUTH_ENABLED=1 TOR_PAID_CHECKOUT_ENABLED=0 TOR_FLOW_VISITS_ENABLED=1 TOR_RECOMMENDATIONS_ENABLED=1 \
    TOR_PUBLIC_ORIGIN="$base" TOR_LISTEN_ADDR=127.0.0.1:3089 DATABASE_URL="$url" \
    ./target/release/tor-web >"$log" 2>&1 &
  pid=$!
  for _ in {1..45}; do curl -fsS "$base/readyz" >/dev/null 2>&1 && break; kill -0 "$pid"; sleep 1; done
  curl -fsS "$base/readyz" >/dev/null || return 1
}
run_stage() {
  local stage="$1" suffix="$2" mode="$3" seconds="$4" blocked=0
  local url="${TEST_DATABASE_URL%/*}/$suffix" p1 p2 p3 sample
  mkdir -p "$root/$stage"
  [[ "$(psql_app "$url" -c 'SELECT current_database(),current_user')" == "$suffix|tor_app" ]] || return 2
  local trace=0 pool_timing=0 budget_control=0
  if [[ "$stage" == compact-budget-180-diagnostic && "$suffix" == tor_scale_budget ]]; then budget_control=1; fi
  if [[ "$stage" == *-diagnostic ]]; then pool_timing=1; fi
  if [[ "$stage" == *-diagnostic || "$stage" == compact-30 || "$stage" == legacy-smoke ]]; then trace=1; fi
  start_server "$url" "$mode" "$root/$stage/server.log" "$trace" "$pool_timing" 0 "$budget_control" || { stop_server; return 2; }
  local before
  before="$(psql_app "$url" -c 'SELECT pg_current_wal_insert_lsn()::text')" || { stop_server; return 2; }
  [[ "$before" =~ ^[0-9A-F]+/[0-9A-F]+$ ]] || { stop_server; return 2; }
  snapshot "$url" >"$root/$stage/before.json" || { stop_server; return 2; }
  # Durably linked pages can expire before a half-hour run ends. Sample the live
  # digests only on this disposable DB, with the same 15 s cadence as WAL metrics.
  local digests="$root/$stage/registered-digests.txt"
  (while kill -0 "$pid" 2>/dev/null; do
    snapshot "$url"
    if [[ "$stage" == compact-30 ]]; then
      psql_app "$url" -c "SELECT encode(digest,'hex') FROM flow_engine_pages" >>"$digests"
    fi
    sleep 15
  done) >"$root/$stage/metrics.ndjson" & meter=$!
  pidstat -h -r -u -p "$pid" 1 >"$root/$stage/cpu-rss.txt" & sample=$!
  TOR_FLOW_SCALE_SECONDS="$seconds" k6 run --summary-export "$root/$stage/background-k6.json" tests/load/flow_next/flow_engine_background_30.js >"$root/$stage/background.log" 2>&1 & p1=$!
  TOR_SCALE_MODE="$mode" TOR_SCALE_TICKS="$seconds" node tests/load/flow_next/flow_engine_browser_30.cjs >"$root/$stage/browser.json" 2>&1 & p2=$!
  TOR_FLOW_SCALE_SECONDS="$seconds" k6 run --summary-export "$root/$stage/progress-k6.json" tests/load/flow_next/flow_engine_progress_30.js >"$root/$stage/progress.log" 2>&1 & p3=$!
  wait "$p1" || blocked=1; wait "$p2" || blocked=1; wait "$p3" || blocked=1;
  kill "$sample" 2>/dev/null || true; wait "$sample" 2>/dev/null || true
  snapshot "$url" >"$root/$stage/after-load.json"
  psql_app "$url" -c "SELECT pg_wal_lsn_diff(pg_current_wal_insert_lsn(),'$before')::bigint" >"$root/$stage/wal-bytes.txt"
  if [[ "$stage" == *-diagnostic || "$stage" == compact-30 ]]; then
    if [[ -n "$meter" ]]; then kill "$meter" 2>/dev/null || true; wait "$meter" 2>/dev/null || true; meter=''; fi
    psql_app "$url" -c "SELECT encode(digest,'hex') FROM flow_engine_pages" >>"$digests"
    LC_ALL=C sort -u "$digests" -o "$digests"
    node - "$root/$stage" <<'NODE' || blocked=1
const fs = require('node:fs');
const out = process.argv[2];
const browser = JSON.parse(fs.readFileSync(out + '/browser.json', 'utf8'));
const server = fs.readFileSync(out + '/server.log', 'utf8');
const registered = new Set(fs.readFileSync(out + '/registered-digests.txt', 'utf8').trim().split('\n').filter(Boolean));
const seen = new Set(browser.samples.map(row => row.marker).filter(Boolean));
const tally = keys => keys.reduce((acc, key) => (acc[key] = (acc[key] || 0) + 1, acc), {});
const progress = JSON.parse(fs.readFileSync(out + '/progress-k6.json', 'utf8'));
console.log('FLOW_SCALE_DIAGNOSTIC ' + JSON.stringify({
  stage: out.split('/').pop(), planned: browser.planned, navigation200: browser.unique200,
  markerStates: tally(browser.samples.map(row => row.markerState ?? String(row.status))),
  legacyRosterSizes: tally(browser.samples.map(row => row.cards ?? 'unknown')),
  p95HomeMs: (() => {
    const ms = browser.samples.map(row => row.latencyMs).filter(Number.isFinite).sort((a,b) => a-b);
    return ms[Math.ceil(0.95 * ms.length) - 1] ?? null;
  })(),
  registered: registered.size, observed: seen.size,
  registeredNotObserved: [...registered].filter(digest => !seen.has(digest)).length,
  observedNotRegistered: [...seen].filter(digest => !registered.has(digest)).length,
  renderRejections: tally(Array.from(server.matchAll(/compact marker omitted.*?reason="?([a-z_]+)"?/g), m => m[1])),
  transport: browser.timingMetrics,
  collectorFailureStages: tally(Array.from(server.matchAll(/compact collector unavailable phase=([a-z_]+) reason=([a-z_]+)/g), m => `${m[1]}_${m[2]}`)),
  registrationDeadlinePhases: tally(Array.from(server.matchAll(/compact registration deadline phase=([a-z_]+)/g), m => m[1])),
  progressUnavailablePhases: tally(Array.from(server.matchAll(/free progress unavailable phase=([a-z_]+)/g), m => m[1])),
  sessionActorFailureStages: tally(Array.from(server.matchAll(/session actor unavailable phase=([a-z_]+) reason=([a-z_]+)/g), m => `${m[1]}_${m[2]}`)),
  progress: Object.fromEntries(Object.entries(progress.metrics).filter(([key]) => /read|write|fail/i.test(key)))
}));
if (out.endsWith('/compact-30') &&
    (seen.size !== browser.planned || registered.size !== seen.size ||
     [...seen].some(digest => !registered.has(digest)))) process.exitCode = 1;
NODE
  fi
  if [[ "$seconds" == 1800 ]]; then
    # No load during this wait. It separately observes accepted-receipt/page drainage and the TTL tail.
    (while kill -0 "$pid" 2>/dev/null; do snapshot "$url"; sleep 15; done) >>"$root/$stage/metrics.ndjson" & meter=$!
    for _ in {1..66}; do
      if [[ "$(psql_app "$url" -c 'SELECT NOT EXISTS(SELECT 1 FROM flow_engine_pages) AND NOT EXISTS(SELECT 1 FROM flow_engine_receipts) AND COALESCE((SELECT sum(pending_receipts) FROM flow_engine_capacity),0)=0')" == t ]]; then
        break
      fi
      sleep 15
    done
    snapshot "$url" >"$root/$stage/after-drain.json"
    psql_app "$url" -c "SELECT row_to_json(h) FROM flow_engine_shadow_hourly h ORDER BY bucket_ms,book_id,surface,campaign_id,slot" >"$root/$stage/matched-cohorts.ndjson"
    psql_app "$url" -c "SELECT NOT EXISTS(SELECT 1 FROM flow_engine_pages) AND NOT EXISTS(SELECT 1 FROM flow_engine_receipts) AND COALESCE((SELECT sum(pending_receipts) FROM flow_engine_capacity),0)=0" >"$root/$stage/drained.txt"
    grep -qx t "$root/$stage/drained.txt" || blocked=1
    # Positive proof is mandatory; emptiness after TTL is not evidence that the traffic was counted.
    local selection_check
    selection_check="$(psql_app "$url" -c 'SELECT COALESCE(sum(selected),0)>0 AND COALESCE(sum(matched),0)>0 AND COALESCE(sum(mismatched),0)=0 AND COALESCE(sum(missing),0)=0 AND COALESCE(sum(boundary),0)=0 FROM flow_engine_shadow_hourly')"
    printf "%s\n" "$selection_check" >"$root/$stage/positive-matched.txt"
    [[ "$selection_check" == t ]] || blocked=1
  fi
  stop_server
  return "$blocked"
}
deny=0
# A release rehearsal on the dedicated synthetic CI branch is not a load rerun.
if [[ "${TOR_SCALE_RELEASE_ONLY:-0}" == 1 ]]; then
  [[ "${TOR_SCALE_FINAL:-0}" != 1 && "${GITHUB_REF:-}" == refs/heads/i/tor-flow-scale-combined-ci ]] || exit 2
  control_url="${TEST_DATABASE_URL%/*}/tor_scale_probe"
  [[ "$(psql_app "$control_url" -c 'SELECT current_database(),current_user')" == 'tor_scale_probe|tor_app' ]] || exit 2
  rm -f "$root/heartbeat-page.digest"
  start_server "$control_url" compact "$root/transport-server.log" 1 0 1 || exit 2
  TOR_TEST_PROOF_DB="$control_url" node tests/load/flow_next/flow_engine_heartbeat_30.cjs
  TOR_TEST_PROOF_DB="$control_url" TOR_TEST_TOR_PID="$pid" node tests/load/flow_next/flow_engine_drain_30.cjs
  wait "$pid"
  pid=''
  echo FLOW_SCALE_RELEASE_CLEAN_EXIT_OK
  start_server "$control_url" legacy "$root/rollback-server.log" || exit 2
  TOR_TEST_HEARTBEAT_MODE=off TOR_TEST_PROOF_DB="$control_url" node tests/load/flow_next/flow_engine_heartbeat_30.cjs
  stop_server
  exit 0
fi
# Compare the same synthetic load on fresh databases, not reused signup sessions.
if [[ "${TOR_SCALE_DIAGNOSTIC:-0}" == 1 && "${TOR_SCALE_FINAL:-0}" != 1 ]]; then
  run_stage legacy-diagnostic tor_scale_legacy legacy 180 || deny=1
  run_stage compact-diagnostic tor_ci compact 180 || deny=1
  # Matched compact control: prevent only the 30-day signal round from
  # claiming this disposable clone, without changing application code or
  # turning off any collectors. Preserve the normal short gate above.
  control_url="${TEST_DATABASE_URL%/*}/tor_scale_probe"
  [[ "$(psql_app "$control_url" -c 'SELECT current_database(),current_user')" == 'tor_scale_probe|tor_app' ]] || exit 2
  [[ "$(psql_app "$control_url" -c "UPDATE flow_signal_rounds SET lease_until_ms=floor(extract(epoch FROM clock_timestamp()+interval '10 minutes')*1000)::bigint WHERE days=30 AND epoch=0 AND NOT committed AND lease_until_ms=0 RETURNING days")" == 30 ]] || exit 2
  run_stage compact-held-30d-diagnostic tor_scale_probe compact 180 || deny=1
  if [[ "${TOR_SCALE_BUDGET_CONTROL:-0}" == 1 ]]; then
    run_stage compact-budget-180-diagnostic tor_scale_budget compact 180 || deny=1
    grep -qx "compact render diagnostic budget_ms=180" "$root/compact-budget-180-diagnostic/server.log" || deny=1
  fi
  normal_log="$root/compact-diagnostic/server.log"
  control_log="$root/compact-held-30d-diagnostic/server.log"
  if grep -Eq 'TOR_FLOW_SIGNAL_SUMMARY .* days=30 ' "$normal_log" &&
     grep -Eq 'TOR_FLOW_SIGNAL_SUMMARY .* days=(1|7|90) ' "$control_log" &&
     ! grep -Eq 'TOR_FLOW_SIGNAL_SUMMARY .* days=30 ' "$control_log" &&
     [[ "$(psql_app "$control_url" -c 'SELECT epoch=0 AND NOT committed AND lease_until_ms>floor(extract(epoch FROM clock_timestamp())*1000)::bigint FROM flow_signal_rounds WHERE days=30')" == t ]]; then
    echo FLOW_SCALE_SIGNAL_CONTROL_OK
  else
    echo FLOW_SCALE_SIGNAL_CONTROL_UNVERIFIED
    deny=1
  fi
  if start_server "$control_url" compact "$root/transport-server.log" 1 0 1; then
    TOR_TEST_PROOF_DB="$control_url" node tests/load/flow_next/flow_engine_lost_html_30.cjs >"$root/transport-proof.log" 2>&1 || deny=1
    TOR_TEST_PROOF_DB="$control_url" node tests/load/flow_next/flow_engine_lock_30.cjs >>"$root/transport-proof.log" 2>&1 || deny=1
    grep -Eq 'compact collector unavailable phase=journal reason=(contended|unavailable)' "$root/transport-server.log" || deny=1
    TOR_TEST_PROOF_DB="$control_url" node tests/load/flow_next/flow_engine_heartbeat_30.cjs >>"$root/transport-proof.log" 2>&1 || deny=1
  else
    deny=1
  fi
  stop_server
  if start_server "$control_url" legacy "$root/rollback-server.log"; then
    TOR_TEST_HEARTBEAT_MODE=off TOR_TEST_PROOF_DB="$control_url" node tests/load/flow_next/flow_engine_heartbeat_30.cjs >>"$root/transport-proof.log" 2>&1 || deny=1
  else
    deny=1
  fi
  stop_server
  if [[ -f "$root/transport-proof.log" ]]; then cat "$root/transport-proof.log"; fi
  exit "$deny"
fi
run_stage legacy-smoke tor_scale_legacy legacy 30 || deny=1
run_stage compact-smoke tor_scale_probe compact 30 || deny=1
# A new candidate starts with smoke only; the user-authorized final window is explicit.
if [[ "${TOR_SCALE_FINAL:-0}" == 1 ]]; then
  # Fit issuance in one database UTC hour where possible, without increasing load.
  phase=$(( $(date -u +%s) % 3600 ))
  if (( phase > 1740 )); then sleep "$((3600 - phase + 5))"; fi
  run_stage compact-30 tor_ci compact 1800 || deny=1
fi
exit "$deny"
