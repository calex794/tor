#!/usr/bin/env bash
# Real Chromium + loopback TOR + disposable PostgreSQL. Never touch VPS.
set -Eeuo pipefail
: "${TEST_DATABASE_URL:?disposable PostgreSQL required}"
if [[ "${GITHUB_ACTIONS:-}" != true || "$TEST_DATABASE_URL" != postgresql://tor_app:*@127.0.0.1:5432/tor_ci ]]; then
  echo 'REC13 browser acceptance is restricted to isolated GitHub Actions tor_ci' >&2
  exit 2
fi
# The specialist REC acceptance keeps its original full (all) path by default.
# Required CI splits the current and historical journeys onto separate PG runners.
rec_lane="${TOR_REC13_LANE:-all}"
case "$rec_lane" in
  all|current|historical) ;;
  *) echo "Invalid TOR_REC13_LANE: $rec_lane" >&2; exit 2 ;;
esac
root="${RUNNER_TEMP:-/tmp}/rec13-browser"
mkdir -p "$root/shots" "$root/node"
exec > >(tee "$root/browser.log") 2>&1
# TIMING: measure required steps in both standalone and reused-browser modes.
ci_rec_started=$SECONDS
ci_rec_step_done() {
  local stage="$1"
  echo "CI_REC13_STEP_SECONDS stage=$stage seconds=$((SECONDS-ci_rec_started))"
  ci_rec_started=$SECONDS
}
# Match the pinned browser version of this runner, including explicit reuse.
ci_playwright_version="${TOR_CI_PLAYWRIGHT_VERSION:-1.56.1}"
case "$ci_playwright_version" in
  1.56.1|1.61.0) ;;
  *) echo 'Unsupported CI Playwright version' >&2; exit 2 ;;
esac
test_build_sha=$(git rev-parse --verify HEAD)
# Fixed synthetic UTC minute crosses the date boundary when displayed in MSK.
test_build_started_at=2026-12-31T21:59:00Z
TOR_BUILD_SHA="$test_build_sha" TOR_BUILD_STARTED_AT="$test_build_started_at" cargo build -p tor-web
ci_rec_step_done "cargo_build"
# The mandatory PostgreSQL job has already installed Playwright and the
# headless Chromium shell. Reuse them only when explicitly requested; keep
# this acceptance script self-contained for its independent workflow.
if [[ "${TOR_REC_REUSE_PLAYWRIGHT:-0}" == 1 ]]; then
  # Playwright's executablePath() points to *headed* Chromium, which is
  # intentionally absent in --only-shell mode. Launch the real headless shell
  # instead, so missing browser dependencies fail before starting the test.
  node -e "const p=require('playwright'); if (require('playwright/package.json').version !== process.argv[1]) process.exit(1); p.chromium.launch({headless:true}).then(b=>b.close()).catch(e=>{console.error(e);process.exit(1)})" "$ci_playwright_version"
  node_path="$PWD/node_modules"
else
  npm install --prefix "$root/node" --no-save "playwright@$ci_playwright_version"
  # Standalone REC acceptance uses the same real headless Chromium as the
  # mandatory PG job. Avoid optional Ubuntu fonts downloaded via apt mirrors.
  "$root/node/node_modules/.bin/playwright" install --only-shell chromium
  node_path="$root/node/node_modules"
fi
ci_rec_step_done "playwright_setup"
: "${LEGACY_ANALYTICS_DATABASE_URL:?explicit legacy 192 database required}"
: "${COLLECTION_RETIREMENT_APP_DATABASE_URL:?installed 190 to current upgrade database required}"
pid=''
lock_probe_pid=''
stop_pg_lock_probe() {
  if [[ -n "$lock_probe_pid" ]]; then
    kill "$lock_probe_pid" 2>/dev/null || true
    wait "$lock_probe_pid" 2>/dev/null || true
    lock_probe_pid=''
  fi
}
# A single read-only observer on the disposable PG18 runner. The output contains
# only PID, wait metadata and whitelisted query *categories*, never raw SQL,
# actor IDs or credentials. This captures the blocker missing from #1134 logs.
start_pg_lock_probe() {
  [[ "$rec_lane" == current ]] || return 0
  # GitHub Actions and the disposable tor_ci URL are mandatory above. Logging
  # affects only this disposable PostgreSQL service, never a deployed server.
  psql -X -v ON_ERROR_STOP=1 -d postgres -c "ALTER SYSTEM SET log_lock_waits = on"
  psql -X -v ON_ERROR_STOP=1 -d postgres -c "ALTER SYSTEM SET deadlock_timeout = '10ms'"
  psql -X -v ON_ERROR_STOP=1 -d postgres -c "SELECT pg_reload_conf()"
  psql -XAtq -v ON_ERROR_STOP=1 -d postgres >"$root/flow-pg-locks.log" 2>&1 <<'SQL' &
SELECT 'FLOW_PG_LOCK_WAIT at='||to_char(clock_timestamp(),'HH24:MI:SS.MS')
 ||' waiter='||w.pid
 ||' blocker='||bp.pid
 ||' wait_event='||coalesce(w.wait_event,'none')
 ||' blocker_state='||coalesce(b.state,'gone')
 ||' blocker_age_ms='||coalesce((extract(epoch FROM clock_timestamp()-b.xact_start)*1000)::bigint::text,'none')
 ||' waiter_sql='||CASE
   WHEN w.query ILIKE '%ril_flow_health_epochs%' THEN 'ril_health_epochs'
   WHEN w.query ILIKE '%ril_flow_health_hourly%' THEN 'ril_health_hourly'
   WHEN w.query ILIKE '%LOCK TABLE books%' THEN 'fixture_books_lock'
   WHEN w.query ILIKE '%flow_observation_health_hourly%' THEN 'observation_health_hourly'
   WHEN w.query ILIKE '%flow_observation_hourly%' THEN 'observation_hourly'
   WHEN w.query ILIKE '%flow_observation_epochs%' THEN 'observation_epochs'
   WHEN w.query ILIKE '%flow_observation_proofs%' THEN 'observation_proofs'
   WHEN w.query ILIKE '%flow_observation_state%' THEN 'observation_state'
   ELSE 'other' END
 ||' blocker_sql='||CASE
   WHEN b.query ILIKE '%ril_flow_health_epochs%' THEN 'ril_health_epochs'
   WHEN b.query ILIKE '%ril_flow_health_hourly%' THEN 'ril_health_hourly'
   WHEN b.query ILIKE '%LOCK TABLE books%' THEN 'fixture_books_lock'
   WHEN b.query ILIKE '%flow_observation_health_hourly%' THEN 'observation_health_hourly'
   WHEN b.query ILIKE '%flow_observation_hourly%' THEN 'observation_hourly'
   WHEN b.query ILIKE '%flow_observation_epochs%' THEN 'observation_epochs'
   WHEN b.query ILIKE '%flow_observation_proofs%' THEN 'observation_proofs'
   WHEN b.query ILIKE '%flow_observation_state%' THEN 'observation_state'
   ELSE 'other' END
FROM pg_stat_activity w
CROSS JOIN LATERAL unnest(pg_blocking_pids(w.pid)) AS bp(pid)
LEFT JOIN pg_stat_activity b ON b.pid=bp.pid
WHERE w.datname='tor_ci';
\watch 0.1
SQL
  lock_probe_pid=$!
  sleep 0.2
  if ! kill -0 "$lock_probe_pid" 2>/dev/null; then
    echo 'FAIL: the isolated PostgreSQL lock-graph witness did not start' >&2
    cat "$root/flow-pg-locks.log" >&2
    exit 1
  fi
}
stop_server() {
  if [[ -n "$pid" ]]; then
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    pid=''
  fi
}
cleanup() {
  result=$?
  stop_pg_lock_probe
  stop_server
  if (( result != 0 )); then
    for server_log in "$root"/server-*.log; do
      if [[ -f "$server_log" ]]; then tail -n 60 "$server_log" >&2; fi
    done
  fi
  exit "$result"
}
trap cleanup EXIT
start_server() {
  local fixture_url="$1"
  local fixture_name="$2"
  local editorial_flag=0
  if [[ "$fixture_name" == current ]]; then editorial_flag=1; fi
  local surprises_optin="${3:-0}"
  local compact_optin="${4:-0}"
  local heartbeat_optin="${5:-0}"
  local compact_test_key=''
  if [[ "$compact_optin" == 1 ]]; then
    compact_test_key="1:$(node -e "process.stdout.write(require('node:crypto').randomBytes(32).toString('base64url'))")"
  fi
  local surprise_test_key=''
  if [[ "$surprises_optin" == 1 ]]; then
    surprise_test_key="$(node -e "process.stdout.write(require('node:crypto').randomBytes(32).toString('base64url'))")"
  fi
  TOR_FLOW_SCALE_DIAGNOSTIC_LOG="$compact_optin" \
  TOR_FLOW_COMPACT_SHADOW_ENABLED="$compact_optin" TOR_FLOW_COMPACT_ACTIVE_KEY="$compact_test_key" \
  TOR_FLOW_HEARTBEAT_SHADOW_ENABLED="$heartbeat_optin" \
  TOR_SURPRISE_HTTP_ENABLED="$surprises_optin" TOR_SURPRISE_HMAC_KEY="$surprise_test_key" \
    TOR_EDITORIAL_PROMOTION_ENABLED="$editorial_flag" TOR_AUTH_ENABLED=1 TOR_FLOW_VISITS_ENABLED=1 TOR_READING_RETURNS_ENABLED=1 TOR_BOOK_READING_RETURNS_ENABLED=1 TOR_RECOMMENDATIONS_ENABLED=1 TOR_REC_ATTRIBUTION_ENABLED=1 TOR_ORGANIC_ATTRIBUTION_ENABLED=1 \
    TOR_PUBLIC_ORIGIN=http://127.0.0.1:3108 TOR_LISTEN_ADDR=127.0.0.1:3108 \
    DATABASE_URL="$fixture_url" ./target/debug/tor-web >"$root/server-$fixture_name.log" 2>&1 &
  pid=$!
  for attempt in $(seq 1 45); do
    if curl --fail --silent http://127.0.0.1:3108/readyz >/dev/null; then break; fi
    kill -0 "$pid"
    sleep 1
  done
  curl --fail --silent http://127.0.0.1:3108/readyz
  if [[ "$fixture_name" == current ]]; then
    ci_rec_step_done "http_ready"
  else
    ci_rec_step_done "http_ready_$fixture_name"
  fi
}
if [[ "$rec_lane" != historical ]]; then
# Start the existing redacted observer before the lifecycle proof, not after it.
start_pg_lock_probe
# No other fixture server is running while the actual process lifecycle is proved.
APP_URL="$TEST_DATABASE_URL" TOR_FLOW_LIFECYCLE_LOGS="$root/lifecycle" node tools/flow_lifecycle_pg.cjs
ci_rec_step_done "flow_process_lifecycle"
# Current business behavior is always exercised behind the installed SQL barrier.
start_server "$TEST_DATABASE_URL" current
NODE_PATH="$node_path" APP_URL="$TEST_DATABASE_URL" \
  TOR_REC_BASE=http://127.0.0.1:3108 TOR_REC_SHOTS="$root/shots" node tools/rec13_browser.cjs
ci_rec_step_done "browser_acceptance"
NODE_PATH="$node_path" APP_URL="$TEST_DATABASE_URL" \
  TOR_AUDIENCE_BASE=http://127.0.0.1:3108 TOR_AUDIENCE_SHOTS="$root/shots" node tools/audience_pg_browser.cjs
ci_rec_step_done "audience_browser_acceptance"
NODE_PATH="$node_path" APP_URL="$TEST_DATABASE_URL" \
  TOR_AUDIENCE_BASE=http://127.0.0.1:3108 TOR_AUDIENCE_SHOTS="$root/shots" node tools/audience_hours_pg_browser.cjs
ci_rec_step_done "audience_hours_browser_acceptance"
NODE_PATH="$node_path" APP_URL="$TEST_DATABASE_URL" \
  TOR_AUDIENCE_BASE=http://127.0.0.1:3108 TOR_AUDIENCE_SHOTS="$root/shots" node tools/flow_visits_pg_browser.cjs
ci_rec_step_done "flow_visits_browser_acceptance"
NODE_PATH="$node_path" APP_URL="$TEST_DATABASE_URL" \
  TOR_AUDIENCE_BASE=http://127.0.0.1:3108 TOR_AUDIENCE_SHOTS="$root/shots" node tools/flow_funnel_pg_browser.cjs
ci_rec_step_done "flow_funnel_browser_acceptance"
NODE_PATH="$node_path" APP_URL="$TEST_DATABASE_URL" \
  TOR_REC_BASE=http://127.0.0.1:3108 TOR_REC_SHOTS="$root/shots" \
  node tools/recommendation_preferences_pg_browser.cjs
ci_rec_step_done "recommendation_preferences_browser_acceptance"
NODE_PATH="$node_path" APP_URL="$TEST_DATABASE_URL" \
  TOR_REC_BASE=http://127.0.0.1:3108 TOR_REC_SHOTS="$root/shots" \
  node tools/contextual_recommendations_pg_browser.cjs
ci_rec_step_done "contextual_recommendations_browser_acceptance"
# Earlier REC/FLOW browser journeys may put this collector into a genuine
# fail-closed 503 state after a bounded PG lock timeout. Run the exposure
# scenario on a fresh real worker and a newer, live database epoch instead of
# retrying its denied callbacks or accepting 503 in place of the required 403.
old_exposure_epoch="$(psql "$TEST_DATABASE_URL" -XAtq -v ON_ERROR_STOP=1 -c 'SELECT COALESCE(MAX(epoch),0) FROM flow_observation_epochs')"
stop_server
mv "$root/server-current.log" "$root/server-current-before-exposure.log"
start_server "$TEST_DATABASE_URL" current
new_exposure_epoch="$(psql "$TEST_DATABASE_URL" -XAtq -v ON_ERROR_STOP=1 -c 'SELECT COALESCE(MAX(epoch),0) FROM flow_observation_epochs')"
if [[ ! "$old_exposure_epoch" =~ ^[0-9]+$ || ! "$new_exposure_epoch" =~ ^[0-9]+$ ]] ||
   (( new_exposure_epoch <= old_exposure_epoch )); then
  echo 'FAIL: EXPOSURE did not start a fresh durable observation epoch' >&2
  exit 1
fi
exposure_epoch_ready="$(psql "$TEST_DATABASE_URL" -XAtq -v ON_ERROR_STOP=1 -c "SELECT EXISTS(SELECT 1 FROM flow_observation_epochs WHERE epoch=$new_exposure_epoch AND NOT retired AND lease_until_ms>floor(extract(epoch FROM clock_timestamp())*1000)::bigint AND confirmed_ms>=floor(extract(epoch FROM clock_timestamp())*1000)::bigint-120000)")"
[[ "$exposure_epoch_ready" == t ]] || {
  echo 'FAIL: EXPOSURE observation epoch has no valid database lease' >&2
  exit 1
}
echo 'CI_EXPOSURE_FRESH_EPOCH_OK'
node --test tools/exposure_client.test.cjs
NODE_PATH="$node_path" APP_URL="$TEST_DATABASE_URL" \
  TOR_EXPOSURE_BASE=http://127.0.0.1:3108 TOR_EXPOSURE_SHOTS="$root/shots" \
  node tools/exposure_pg_browser.cjs
ci_rec_step_done "anonymous_exposure_browser_acceptance"
NODE_PATH="$node_path" APP_URL="$TEST_DATABASE_URL" \
  TOR_EXPOSURE_BASE=http://127.0.0.1:3108 TOR_EXPOSURE_SHOTS="$root/shots" \
  node tools/exposure_report_pg_browser.cjs
ci_rec_step_done "exposure_report_browser_acceptance"
NODE_PATH="$node_path" APP_URL="$TEST_DATABASE_URL" \
  TOR_REC_BASE=http://127.0.0.1:3108 TOR_REC_SHOTS="$root/shots" \
  TOR_TEST_BUILD_SHA="$test_build_sha" TOR_TEST_BUILD_STARTED_AT="$test_build_started_at" \
  node tools/rec_shares_admin_pg_browser.cjs
ci_rec_step_done "rec_shares_admin_browser_acceptance"
# Issue #1134: preceding REC/FLOW browser journeys can leave this collector
# degraded after a bounded PG lock timeout. Require a new real process and
# durable DB epoch for EDITORIAL, not a retry-until-green of failed callbacks.
# The following browser still demands genuine HTTP 204 and a persisted view.
old_editorial_epoch="$(psql "$TEST_DATABASE_URL" -XAtq -v ON_ERROR_STOP=1 -c 'SELECT COALESCE(MAX(epoch),0) FROM flow_observation_epochs')"
stop_server
mv "$root/server-current.log" "$root/server-current-before-editorial.log"
# The isolated shadow suite owns all compact rows from this point until teardown.
compact_empty="$(psql "$TEST_DATABASE_URL" -XAtq -v ON_ERROR_STOP=1 -c 'SELECT NOT EXISTS(SELECT 1 FROM flow_engine_pages) AND NOT EXISTS(SELECT 1 FROM flow_engine_hourly) AND NOT EXISTS(SELECT 1 FROM flow_engine_shadow_hourly) AND NOT EXISTS(SELECT 1 FROM flow_engine_capacity WHERE live_cards<>0 OR pending_receipts<>0)')"
[[ "$compact_empty" == t ]]
start_server "$TEST_DATABASE_URL" current 0 1
new_editorial_epoch="$(psql "$TEST_DATABASE_URL" -XAtq -v ON_ERROR_STOP=1 -c 'SELECT COALESCE(MAX(epoch),0) FROM flow_observation_epochs')"
if [[ ! "$old_editorial_epoch" =~ ^[0-9]+$ || ! "$new_editorial_epoch" =~ ^[0-9]+$ ]] ||
   (( new_editorial_epoch <= old_editorial_epoch )); then
  echo 'FAIL: EDITORIAL did not start a fresh durable observation epoch' >&2
  exit 1
fi
editorial_epoch_ready="$(psql "$TEST_DATABASE_URL" -XAtq -v ON_ERROR_STOP=1 -c "SELECT EXISTS(SELECT 1 FROM flow_observation_epochs WHERE epoch=$new_editorial_epoch AND NOT retired AND lease_until_ms>floor(extract(epoch FROM clock_timestamp())*1000)::bigint AND confirmed_ms>=floor(extract(epoch FROM clock_timestamp())*1000)::bigint-120000)")"
[[ "$editorial_epoch_ready" == t ]] || {
  echo 'FAIL: EDITORIAL observation epoch has no valid database lease' >&2
  exit 1
}
echo 'CI_EDITORIAL_FRESH_EPOCH_OK'
NODE_PATH="$node_path" APP_URL="$TEST_DATABASE_URL" TOR_EDITORIAL_EXPECT_OBSERVATIONS=1 TOR_EDITORIAL_EXPECT_COMPACT=1 \
  TOR_EDITORIAL_BASE=http://127.0.0.1:3108 TOR_EDITORIAL_SHOTS="$root/shots" \
  node tools/editorial_pg_browser.cjs
ci_rec_step_done "editorial_promotion_browser_acceptance"
stop_server
# Exercise the real managed opt-in separately from the legacy browser journeys.
start_server "$TEST_DATABASE_URL" compact 0 1 1
NODE_PATH="$node_path" APP_URL="$TEST_DATABASE_URL" \
  TOR_EXPOSURE_BASE=http://127.0.0.1:3108 node tools/flow_engine_pg_browser.cjs
ci_rec_step_done "flow_engine_browser_acceptance"
stop_server
# All compact rows belong to these isolated, sequential test processes.
# Audit reservations before removing fixture evidence; never repair live data.
psql "$TEST_DATABASE_URL" -XAtq -v ON_ERROR_STOP=1 <<'SQL'
BEGIN;
DO $fixture_reconcile$
BEGIN
 IF EXISTS (
   SELECT 1 FROM flow_engine_capacity c
   WHERE c.live_cards<>(SELECT COALESCE(sum(p.cards),0) FROM flow_engine_pages p WHERE p.shard=c.shard)
      OR c.pending_receipts<>(SELECT COALESCE(sum(p.pending_count),0) FROM flow_engine_pages p WHERE p.shard=c.shard)
      OR c.pending_receipts<>(SELECT count(*) FROM flow_engine_receipts r JOIN flow_engine_pages p ON p.digest=r.page WHERE p.shard=c.shard AND NOT r.applied)
 ) THEN RAISE EXCEPTION 'fixture compact reservations diverged'; END IF;
END;
$fixture_reconcile$;
DELETE FROM flow_engine_receipts;
DELETE FROM flow_engine_pages;
DELETE FROM flow_engine_hourly;
DELETE FROM flow_engine_shadow_hourly;
DELETE FROM flow_engine_heartbeat_hourly;
UPDATE flow_engine_capacity SET live_cards=0,pending_receipts=0;
COMMIT;
SQL
echo 'FLOW_ENGINE_FIXTURE_RECONCILED_OK'
NODE_PATH="$node_path" APP_URL="$TEST_DATABASE_URL" \
  TOR_SIGNALS_SHOTS="$root/shots" bash tools/flow_signals_browser_acceptance.sh
ci_rec_step_done "flow_signals_browser_acceptance"
NODE_PATH="$node_path" APP_URL="$TEST_DATABASE_URL" \
  TOR_CATALOG_INTEREST_SHOTS="$root/shots" TOR_CATALOG_INTEREST_LOG="$root/server-catalog-interest.log" \
  bash tools/flow_catalog_interest_browser_acceptance.sh
ci_rec_step_done "catalog_interest_browser_acceptance"
# Isolated surprise UI: enabled only for a disposable tor_ci Chromium receipt.
start_server "$TEST_DATABASE_URL" surprises 1
NODE_PATH="$node_path" TEST_DATABASE_URL="$TEST_DATABASE_URL" \
  TOR_SURPRISE_BASE=http://127.0.0.1:3108 TOR_SURPRISE_SHOTS="$root/shots" \
  node tools/surprise_pg_browser.cjs
ci_rec_step_done "surprise_chromium_acceptance"
# End-of-lane HOME-FEED witness uses the existing real browser/server and
# disposable database. No screenshots or additional build/runner.
NODE_PATH="$node_path" APP_URL="$TEST_DATABASE_URL" \
  TOR_REC_BASE=http://127.0.0.1:3108 node tools/home_release_feed_browser.cjs
ci_rec_step_done "home_release_feed_browser_acceptance"
stop_server
fi
if [[ "$rec_lane" != current ]]; then
# Historical collector/report arithmetic remains executable in its own 192 database.
# No current-schema trigger is disabled and no application collection bypass is added.
start_server "$LEGACY_ANALYTICS_DATABASE_URL" legacy192
NODE_PATH="$node_path" APP_URL="$LEGACY_ANALYTICS_DATABASE_URL" \
  TOR_AUDIENCE_BASE=http://127.0.0.1:3108 TOR_AUDIENCE_SHOTS="$root/shots" node tools/audience_sources_pg_browser.cjs
ci_rec_step_done "legacy192_audience_sources_browser_acceptance"
NODE_PATH="$node_path" APP_URL="$LEGACY_ANALYTICS_DATABASE_URL" \
  TOR_AUDIENCE_BASE=http://127.0.0.1:3108 TOR_AUDIENCE_SHOTS="$root/shots" node tools/audience_books_pg_browser.cjs
ci_rec_step_done "legacy192_audience_books_browser_acceptance"
NODE_PATH="$node_path" APP_URL="$LEGACY_ANALYTICS_DATABASE_URL" \
  TOR_AUDIENCE_BASE=http://127.0.0.1:3108 TOR_AUDIENCE_SHOTS="$root/shots" node tools/audience_groups_pg_browser.cjs
ci_rec_step_done "legacy192_audience_groups_browser_acceptance"
NODE_PATH="$node_path" APP_URL="$LEGACY_ANALYTICS_DATABASE_URL" \
  TOR_AUDIENCE_BASE=http://127.0.0.1:3108 TOR_AUDIENCE_SHOTS="$root/shots" node tools/audience_returns_pg_browser.cjs
ci_rec_step_done "legacy192_audience_returns_browser_acceptance"
NODE_PATH="$node_path" APP_URL="$LEGACY_ANALYTICS_DATABASE_URL" \
  TOR_AUDIENCE_BASE=http://127.0.0.1:3108 TOR_AUDIENCE_SHOTS="$root/shots" node tools/audience_book_returns_pg_browser.cjs
ci_rec_step_done "legacy192_audience_book_returns_browser_acceptance"
NODE_PATH="$node_path" APP_URL="$LEGACY_ANALYTICS_DATABASE_URL" \
  TOR_AUDIENCE_BASE=http://127.0.0.1:3108 TOR_AUDIENCE_SHOTS="$root/shots" node tools/audience_group_returns_pg_browser.cjs
ci_rec_step_done "legacy192_audience_group_returns_browser_acceptance"
stop_server
# This database was genuinely upgraded from accepted 190 and drained by the bounded port.
start_server "$COLLECTION_RETIREMENT_APP_DATABASE_URL" installed-upgrade
NODE_PATH="$node_path" APP_URL="$COLLECTION_RETIREMENT_APP_DATABASE_URL" \
  TOR_AUDIENCE_BASE=http://127.0.0.1:3108 TOR_AUDIENCE_SHOTS="$root/shots" node tools/analytics_retirement_pg_browser.cjs
ci_rec_step_done "installed_retirement_browser_acceptance"
stop_server
fi
