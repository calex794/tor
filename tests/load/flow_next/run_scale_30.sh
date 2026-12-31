#!/usr/bin/env bash
# Standalone FLOW standard: disposable local fixture only. No dual recording.
set -euo pipefail
export TOR_SCALE_FIXTURE_ACK=synthetic-only
base=http://127.0.0.1:3089
[[ "${TOR_SCALE_ORIGIN:-}" == "$base" ]] || exit 2
root="${RUNNER_TEMP:?}/tor-flow-scale-30"
mkdir -p "$root"
[[ "${GITHUB_ACTIONS:-}" == true && "${TEST_DATABASE_URL:-}" =~ ^postgresql://tor_app:[a-zA-Z0-9._-]+@127\.0\.0\.1:5432/tor_ci$ ]] || exit 2
pid='' meter='' sample='' pg_sample=''
stop_meter() {
  if [[ -n "$meter" ]]; then kill "$meter" 2>/dev/null || true; wait "$meter" 2>/dev/null || true; meter=''; fi
}
stop_samples() {
  for p in "$sample" "$pg_sample"; do
    if [[ -n "$p" ]]; then kill "$p" 2>/dev/null || true; wait "$p" 2>/dev/null || true; fi
  done
  sample='' pg_sample=''
}
stop_server() {
  stop_meter
  stop_samples
  if [[ -n "$pid" ]]; then kill -TERM "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; pid=''; fi
}
trap stop_server EXIT
psql_app() { local url="$1"; shift; psql -X -qAt -v ON_ERROR_STOP=1 "$url" "$@"; }
snapshot() {
  psql_app "$1" -c "SELECT json_build_object('at',clock_timestamp(),'wal',pg_current_wal_insert_lsn()::text,'live',sum(live_cards),'pending',sum(pending_receipts),'largest_shard',max(live_cards),'page_bytes',pg_total_relation_size('flow_engine_pages'),'receipt_bytes',pg_total_relation_size('flow_engine_receipts'),'hourly_bytes',pg_total_relation_size('flow_engine_hourly'),'database_bytes',pg_database_size(current_database())) FROM flow_engine_capacity"
}
legacy_empty() {
  psql_app "$1" -c "SELECT NOT (EXISTS(SELECT 1 FROM flow_observation_proofs) OR EXISTS(SELECT 1 FROM flow_observation_hourly) OR EXISTS(SELECT 1 FROM flow_engine_shadow_links) OR EXISTS(SELECT 1 FROM flow_engine_shadow_hourly))"
}
projection_clear() {
  psql_app "$1" -c "SELECT NOT (EXISTS(SELECT 1 FROM flow_engine_pages WHERE NOT opportunities_applied OR pending_count>0) OR EXISTS(SELECT 1 FROM flow_engine_receipts WHERE NOT applied) OR EXISTS(SELECT 1 FROM flow_engine_capacity WHERE pending_receipts>0))"
}
start_server() {
  local url="$1" log="$2" key
  key="1:$(node -e 'process.stdout.write(require("node:crypto").randomBytes(32).toString("base64url"))')"
  TOR_FLOW_MODE=compact TOR_FLOW_COMPACT_SHADOW_ENABLED=0 TOR_FLOW_COMPACT_ACTIVE_KEY="$key" \
    TOR_FLOW_SCALE_DIAGNOSTIC_LOG=1 TOR_AUTH_ENABLED=1 TOR_PAID_CHECKOUT_ENABLED=0 \
    TOR_FLOW_VISITS_ENABLED=1 TOR_RECOMMENDATIONS_ENABLED=1 \
    TOR_PUBLIC_ORIGIN="$base" TOR_LISTEN_ADDR=127.0.0.1:3089 DATABASE_URL="$url" \
    ./target/release/tor-web >"$log" 2>&1 &
  pid=$!
  for _ in {1..45}; do curl -fsS "$base/readyz" >/dev/null 2>&1 && break; kill -0 "$pid"; sleep 1; done
  curl -fsS "$base/readyz" >/dev/null || return 1
}
run_stage() {
  local stage="$1" seconds="$2" url="$TEST_DATABASE_URL" blocked=0 p1 p2 p3 before db=tor_ci
  if [[ "$stage" == reach-* ]]; then
    db=tor_reach_probe
    url="${TEST_DATABASE_URL%/*}/$db"
  fi
  local out="$root/$stage" digests="$root/$stage/registered-digests.txt"
  mkdir -p "$out"
  [[ "$(psql_app "$url" -c 'SELECT current_database(),current_user')" == "$db|tor_app" ]] || return 2
  [[ "$(legacy_empty "$url")" == t ]] || return 2
  [[ "$(psql_app "$url" -c 'SELECT NOT (EXISTS(SELECT 1 FROM flow_engine_hourly) OR EXISTS(SELECT 1 FROM flow_engine_pages) OR EXISTS(SELECT 1 FROM flow_engine_receipts))')" == t ]] || return 2
  start_server "$url" "$out/server.log" || { stop_server; return 2; }
  if [[ "$db" == tor_reach_probe ]]; then
    # Authenticated requests use the full visibility predicate. Preload the
    # shared ranked generation with HEAD (no compact GET registration).
    # All measured requests must still render the strip and match the ledger.
    local warm=false attempt
    for attempt in {1..30}; do
      curl -fsSI --max-time 4 "$base/" >/dev/null || { stop_server; return 2; }
      if grep -Eq 'TOR_HOME_REFRESH_SAMPLE .*route=full rows=[1-9][0-9]* stage=done success=true ' "$out/server.log"; then
        warm=true
        break
      fi
      sleep 1
    done
    if [[ "$warm" != true ]] || [[ "$(psql_app "$url" -c 'SELECT count(*) FROM flow_engine_pages')" != 0 ]]; then
      echo 'Reach fixture needs a ready HOME index and an empty FLOW journal' >&2
      stop_server
      return 2
    fi
    echo FLOW_REACH_RANKED_HOME_READY
  fi
  before="$(psql_app "$url" -c 'SELECT pg_current_wal_insert_lsn()::text')" || { stop_server; return 2; }
  [[ "$before" =~ ^[0-9A-F]+/[0-9A-F]+$ ]] || { stop_server; return 2; }
  snapshot "$url" >"$out/before.json" || { stop_server; return 2; }
  (while kill -0 "$pid" 2>/dev/null; do
    snapshot "$url"
    psql_app "$url" -c "SELECT encode(digest,'hex') FROM flow_engine_pages" >>"$digests"
    sleep 15
  done) >"$out/metrics.ndjson" & meter=$!
  pidstat -h -r -u -p "$pid" 1 >"$out/cpu-rss.txt" & sample=$!
  pidstat -h -r -u -C '^postgres$' 1 >"$out/postgres-cpu-rss.txt" & pg_sample=$!
  TOR_FLOW_SCALE_SECONDS="$seconds" k6 run --summary-export "$out/background-k6.json" tests/load/flow_next/flow_engine_background_30.js >"$out/background.log" 2>&1 & p1=$!
  TOR_SCALE_TICKS="$seconds" node tests/load/flow_next/flow_engine_browser_30.cjs >"$out/browser.json" 2>&1 & p2=$!
  TOR_FLOW_SCALE_SECONDS="$seconds" k6 run --summary-export "$out/progress-k6.json" tests/load/flow_next/flow_engine_progress_30.js >"$out/progress.log" 2>&1 & p3=$!
  # Preserve every child exit status while retaining the evidence from the
  # other workers. Report only fixed labels and numeric exit codes.
  local child_status
  wait "$p1" || { child_status=$?; echo "FLOW_SCALE_CHILD_FAILED stage=$stage worker=background exit=$child_status" >&2; blocked=1; }
  wait "$p2" || { child_status=$?; echo "FLOW_SCALE_CHILD_FAILED stage=$stage worker=browser exit=$child_status" >&2; blocked=1; }
  wait "$p3" || { child_status=$?; echo "FLOW_SCALE_CHILD_FAILED stage=$stage worker=progress exit=$child_status" >&2; blocked=1; }
  stop_samples
  snapshot "$url" >"$out/after-load.json" || blocked=1
  psql_app "$url" -c "SELECT pg_wal_lsn_diff(pg_current_wal_insert_lsn(),'$before')::bigint" >"$out/wal-bytes.txt" || blocked=1
  stop_meter
  psql_app "$url" -c "SELECT encode(digest,'hex') FROM flow_engine_pages" >>"$digests" || blocked=1
  LC_ALL=C sort -u "$digests" -o "$digests"
  # Wait for the accepted journal to settle, not for witness expiry.
  for _ in {1..60}; do [[ "$(projection_clear "$url")" == t ]] && break; sleep 0.5; done
  projection_clear "$url" >"$out/projected.txt"
  legacy_empty "$url" >"$out/legacy-empty.txt"
  psql_app "$url" -c "SELECT json_build_object('opportunities',COALESCE(sum(opportunities),0),'rendered',COALESCE(sum(rendered),0),'views',COALESCE(sum(views),0),'clicks',COALESCE(sum(clicks),0)) FROM flow_engine_hourly" >"$out/aggregate.json"
  node - "$out" <<'NODE' || blocked=1
const assert = require('node:assert/strict');
const fs = require('node:fs');
const out = process.argv[2];
const browser = JSON.parse(fs.readFileSync(out + '/browser.json', 'utf8'));
const server = fs.readFileSync(out + '/server.log', 'utf8');
const registered = new Set(fs.readFileSync(out + '/registered-digests.txt', 'utf8').trim().split('\n').filter(Boolean));
const seen = new Set(browser.samples.map(row => row.marker).filter(Boolean));
const actual = JSON.parse(fs.readFileSync(out + '/aggregate.json', 'utf8'));
const tally = keys => keys.reduce((acc, key) => (acc[key] = (acc[key] || 0) + 1, acc), {});
const progress = JSON.parse(fs.readFileSync(out + '/progress-k6.json', 'utf8'));
const projected = fs.readFileSync(out + '/projected.txt', 'utf8').trim() === 't';
const legacyEmpty = fs.readFileSync(out + '/legacy-empty.txt', 'utf8').trim() === 't';
const ms = browser.samples.map(row => row.latencyMs).filter(Number.isFinite).sort((a,b) => a-b);
const summary = {stage: out.split('/').pop(), planned: browser.planned, navigation200: browser.unique200,
  markerStates: tally(browser.samples.map(row => row.markerState ?? String(row.status))),
  p95HomeMs: ms[Math.ceil(0.95 * ms.length) - 1] ?? null,
  populatedPromoPages: browser.populatedPromoPages, promoCards: browser.promoCards,
  registered: registered.size, observed: seen.size,
  registeredNotObserved: [...registered].filter(digest => !seen.has(digest)).length,
  observedNotRegistered: [...seen].filter(digest => !registered.has(digest)).length,
  renderRejections: tally(Array.from(server.matchAll(/compact marker omitted.*?reason="?([a-z_]+)"?/g), m => m[1])),
  registrationDeadlinePhases: tally(Array.from(server.matchAll(/compact registration deadline phase=([a-z_]+)/g), m => m[1])),
  transport: browser.timingMetrics, expected: browser.expected, actual, projected, legacyEmpty,
  progress: Object.fromEntries(Object.entries(progress.metrics).filter(([key]) => /read|write|fail/i.test(key)))};
console.log('FLOW_STANDARD_DIAGNOSTIC ' + JSON.stringify(summary));
assert.equal(browser.mode, 'standalone');
assert.equal(browser.consistent, browser.planned);
assert.equal(browser.foreground, browser.planned);
assert.equal(browser.populatedPromoPages, browser.planned, 'fixture home showcase must not disappear');
assert.equal(seen.size, browser.planned);
assert.equal(summary.registeredNotObserved, 0);
assert.equal(summary.observedNotRegistered, 0);
assert.equal(browser.timingMetrics.legacyRequests, 0);
assert.equal(browser.expected.unknown, 0);
assert.equal(browser.expected.incompletePages, 0);
assert.equal(browser.expected.unacknowledgedFrames, 0);
assert.ok(browser.expected.totals.opportunities > 0 && browser.expected.totals.views > 0);
assert.equal(projected, true);
assert.equal(legacyEmpty, true);
assert.deepEqual(actual, browser.expected.totals);
console.log('FLOW_STANDARD_INDEPENDENT_ORACLE_OK');
NODE
  if [[ "$db" == tor_reach_probe ]]; then
    psql_app "$url" -c "SELECT json_build_object(
      'covered', (SELECT coalesce(sum(covered_views),0) FROM flow_reach_coverage WHERE scope=0),
      'book_views', (SELECT coalesce(sum(covered_views),0) FROM flow_reach_coverage WHERE scope>0),
      'pending_claims', (SELECT count(*) FROM flow_engine_receipts WHERE reach_claim IS NOT NULL),
      'orphaned', (SELECT count(*) FROM flow_reach_coverage LEFT JOIN flow_reach_sketch USING(day_ms,scope,domain) WHERE bytes IS NULL),
      'bytes', pg_total_relation_size('flow_reach_coverage')+pg_total_relation_size('flow_reach_sketch'))" >"$out/reach.json" || blocked=1
    node - "$out" <<'NODE' || blocked=1
const assert = require('node:assert/strict');
const out = process.argv[2];
const {covered, book_views, pending_claims, orphaned, bytes} = require(out+'/reach.json');
const {expected} = require(out+'/browser.json');
assert.ok(covered > 0 && bytes > 0);
assert.equal(covered, expected.totals.views);
assert.equal(book_views, covered);
assert.equal(pending_claims, 0);
assert.equal(orphaned, 0);
console.log('FLOW_HLL_LIVE_PARITY_OK', {covered, bytes});
NODE
  else
    [[ "$(psql_app "$url" -c 'SELECT NOT EXISTS(SELECT 1 FROM flow_reach_coverage) AND NOT EXISTS(SELECT 1 FROM flow_engine_pages WHERE reach_binding IS NOT NULL)')" == t ]] || blocked=1
  fi
  snapshot "$url" >"$out/after-projection.json" || blocked=1
  if [[ "$seconds" == 1800 ]]; then
    # Observe the real TTL tail; no extra browser traffic after the 30-minute window.
    for _ in {1..66}; do
      [[ "$(psql_app "$url" -c 'SELECT NOT EXISTS(SELECT 1 FROM flow_engine_pages) AND NOT EXISTS(SELECT 1 FROM flow_engine_receipts) AND COALESCE((SELECT sum(pending_receipts+live_cards) FROM flow_engine_capacity),0)=0')" == t ]] && break
      sleep 15
    done
    snapshot "$url" >"$out/after-drain.json"
    [[ "$(psql_app "$url" -c 'SELECT NOT EXISTS(SELECT 1 FROM flow_engine_pages) AND NOT EXISTS(SELECT 1 FROM flow_engine_receipts) AND COALESCE((SELECT sum(pending_receipts+live_cards) FROM flow_engine_capacity),0)=0')" == t ]] || blocked=1
    [[ "$(legacy_empty "$url")" == t ]] || blocked=1
  fi
  stop_server
  return "$blocked"
}
run_recovery() {
  local url="${TEST_DATABASE_URL%/*}/tor_scale_probe" blocked=0
  [[ "$(psql_app "$url" -c 'SELECT current_database(),current_user')" == 'tor_scale_probe|tor_app' ]] || return 2
  [[ "$(legacy_empty "$url")" == t ]] || return 2
  if start_server "$url" "$root/transport-server.log"; then
    TOR_TEST_PROOF_DB="$url" node tests/load/flow_next/flow_engine_lost_html_30.cjs >"$root/transport-proof.log" 2>&1 || blocked=1
    TOR_TEST_PROOF_DB="$url" node tests/load/flow_next/flow_engine_lock_30.cjs >>"$root/transport-proof.log" 2>&1 || blocked=1
    grep -Eq 'compact collector unavailable phase=journal reason=(contended|unavailable)' "$root/transport-server.log" || blocked=1
  else
    blocked=1
  fi
  stop_server
  if [[ -f "$root/transport-proof.log" ]]; then cat "$root/transport-proof.log"; fi
  node --check tests/load/flow_next/flow_engine_recovery_30.cjs || return 2
  TOR_TEST_PROOF_DB="$url" node tests/load/flow_next/flow_engine_recovery_30.cjs 2>&1 | tee "$root/recovery-proof.log" || blocked=1
  [[ "$(legacy_empty "$url")" == t ]] || blocked=1
  return "$blocked"
}
# Separate disposable copy of the exact same seeded million-book catalogue.
# The standard stage retains its unchanged anonymous workload and assertions.
run_reach() (
  [[ "$PGHOST" == 127.0.0.1 && "$PGDATABASE" == postgres && "$PGUSER" == postgres ]] || exit 2
  [[ "$MIGRATOR_URL" =~ ^postgresql://tor_migrator:[a-zA-Z0-9._-]+@127\.0\.0\.1:5432/tor_ci$ ]] || exit 2
  [[ "$(psql_app "$TEST_DATABASE_URL" -c "SELECT current_setting('tor.flow_scale_ci',true)")" == disposable ]] || exit 2
  psql -X -v ON_ERROR_STOP=1 -c 'CREATE DATABASE tor_reach_probe TEMPLATE tor_scale_probe OWNER tor_migrator' || exit 2
  psql -X -v ON_ERROR_STOP=1 -c 'REVOKE ALL ON DATABASE tor_reach_probe FROM PUBLIC; GRANT CONNECT ON DATABASE tor_reach_probe TO tor_app' || exit 2
  psql_app "${MIGRATOR_URL%/*}/tor_reach_probe" -c "INSERT INTO flow_reach_policy(singleton,enabled,keep_days,min_accounts,max_bytes,valid_from_ms,invalidate_on_delete) VALUES(true,true,7,2,268435456,0,true)" || exit 2
  export TOR_FLOW_REACH_ENABLED=1 TOR_HOME_RANKED_ENABLED=1 TOR_CI_PERF02_POOL_TIMING=1
  TOR_FLOW_REACH_ACTIVE_KEY="1:$(node -e 'process.stdout.write(require("node:crypto").randomBytes(32).toString("base64url"))')" || exit 2
  export TOR_FLOW_REACH_ACTIVE_KEY
  trap stop_server EXIT
  if [[ "${TOR_SCALE_FINAL:-0}" == 1 ]]; then
    run_stage reach-30 1800
  else
    run_stage reach-diagnostic 180
  fi
)
deny=0
if [[ "${TOR_SCALE_FINAL:-0}" == 1 ]]; then
  run_stage standard-30 1800 || deny=1
else
  run_stage standard-diagnostic 180 || deny=1
fi
run_reach || deny=1
run_recovery || deny=1
exit "$deny"
