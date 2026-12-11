#!/usr/bin/env bash
# Evidence only. Never merge this temporary diagnostic into main.
set -euo pipefail

[[ "$GITHUB_ACTIONS" == true && "$GITHUB_EVENT_NAME" == pull_request &&
   "$GITHUB_HEAD_REF" == i/editorial-pg-diag-886 &&
   "$PGHOST" == 127.0.0.1 && "${PGPORT:-5432}" == 5432 && "$PGDATABASE" == postgres &&
   "$PGUSER" == postgres && "$PGPASSWORD" == isolated-ci-only &&
   "$TEST_DATABASE_URL" == postgresql://tor_app:isolated-app@127.0.0.1:5432/tor_ci &&
   "$MIGRATOR_URL" == postgresql://tor_migrator:isolated-migrate@127.0.0.1:5432/tor_ci &&
   "$TOR_EDITORIAL_PG_CONTAINER" =~ ^[0-9a-f]{12,64}$ ]] ||
  { echo "Refusing non-isolated diagnostic" >&2; exit 1; }

out="$RUNNER_TEMP/editorial-timeout-diagnostic"
mkdir -p "$out"
git rev-parse HEAD > "$out/commit.txt"
sha256sum crates/ads/src/repositories/editorial/serving.rs \
  crates/ads/src/repositories/editorial/mod.rs \
  crates/ads/tests/editorial_pg.rs > "$out/source-sha256.txt"
rustc -Vv > "$out/rustc.txt"
docker inspect --format '{{.Config.Image}} {{.HostConfig.ShmSize}} {{.Image}}' \
  "$TOR_EDITORIAL_PG_CONTAINER" > "$out/postgres-container.txt"
nproc > "$out/cpu-count.txt"
bash tools/ci_prepare_isolated_pg.sh
psql -X -qAt -v ON_ERROR_STOP=1 -c \
  "SELECT version(); SHOW shared_buffers; SHOW max_parallel_workers; SHOW max_parallel_workers_per_gather; SHOW dynamic_shared_memory_type" \
  > "$out/pg-config.txt"

DATABASE_URL="$MIGRATOR_URL" cargo run --locked -p tor-migrations --bin tor-migrate
DATABASE_URL="$MIGRATOR_URL" cargo run --locked -p tor-migrations --bin tor-migrate
cargo test --locked -p tor-ads --test editorial_pg --no-run

app_count() {
  psql -X -qAt -v ON_ERROR_STOP=1 "$TEST_DATABASE_URL" -c \
    "SELECT count(*) FROM rec_materializable_books WHERE access_level='basic'"
}
assert_identity() {
  [[ "$(psql -X -qAt -v ON_ERROR_STOP=1 "$TEST_DATABASE_URL" -c \
    'SELECT current_database(),current_user')" == 'tor_ci|tor_app' ]]
}
assert_identity
small_count="$(app_count)"
[[ "$small_count" =~ ^[0-9]+$ ]]
printf 'small\t%s\n' "$small_count" > "$out/catalogs.tsv"
psql -X -v ON_ERROR_STOP=1 -c \
  "CREATE DATABASE tor_ci_editorial_small TEMPLATE tor_ci OWNER tor_migrator"
psql -X -v ON_ERROR_STOP=1 "$TEST_DATABASE_URL" <<'SQL'
INSERT INTO books(source_identity,target_language,title,visibility,access_level,genres,tags,fandoms)
SELECT 'ci:editorial-diag:' || n,'ru','Editorial background ' || n,'public','basic',
       ARRAY['ci-genre'],ARRAY['ci-tag'],ARRAY['ci-fandom']
FROM generate_series(1,10000) n;
SQL
psql -X -v ON_ERROR_STOP=1 "$MIGRATOR_URL" -c 'ANALYZE'
dense_count="$(app_count)"
[[ "$dense_count" =~ ^[0-9]+$ && "$dense_count" -eq "$((small_count + 10000))" ]]
printf 'dense\t%s\n' "$dense_count" >> "$out/catalogs.tsv"
psql -X -v ON_ERROR_STOP=1 -c \
  "CREATE DATABASE tor_ci_editorial_dense TEMPLATE tor_ci OWNER tor_migrator"

reset_db() {
  local profile="$1"
  [[ "$profile" == small || "$profile" == dense ]]
  psql -X -v ON_ERROR_STOP=1 -c 'DROP DATABASE tor_ci WITH (FORCE)'
  psql -X -v ON_ERROR_STOP=1 -c \
    "CREATE DATABASE tor_ci TEMPLATE tor_ci_editorial_$profile OWNER tor_migrator"
  assert_identity
  if [[ "$profile" == small ]]; then
    [[ "$(app_count)" == "$small_count" ]]
  else
    [[ "$(app_count)" == "$dense_count" ]]
  fi
  # Only on this disposable database/role. No changes to application timeouts.
  psql -X -v ON_ERROR_STOP=1 <<'SQL'
ALTER ROLE tor_app IN DATABASE tor_ci SET log_min_duration_statement = 0;
ALTER ROLE tor_app IN DATABASE tor_ci SET log_parameter_max_length = 0;
ALTER ROLE tor_app IN DATABASE tor_ci SET log_parameter_max_length_on_error = 0;
ALTER ROLE tor_app IN DATABASE tor_ci SET log_error_verbosity = 'verbose';
ALTER ROLE tor_app IN DATABASE tor_ci SET log_lock_waits = on;
SQL
}
enable_plans() {
  # Extra diagnostic pass only; instrumentation overhead is NOT baseline timing.
  psql -X -v ON_ERROR_STOP=1 <<'SQL'
ALTER ROLE tor_app IN DATABASE tor_ci SET session_preload_libraries = 'auto_explain';
ALTER ROLE tor_app IN DATABASE tor_ci SET auto_explain.log_min_duration = '0ms';
ALTER ROLE tor_app IN DATABASE tor_ci SET auto_explain.log_analyze = on;
ALTER ROLE tor_app IN DATABASE tor_ci SET auto_explain.log_buffers = on;
ALTER ROLE tor_app IN DATABASE tor_ci SET auto_explain.log_timing = off;
ALTER ROLE tor_app IN DATABASE tor_ci SET auto_explain.log_settings = on;
ALTER ROLE tor_app IN DATABASE tor_ci SET auto_explain.log_parameter_max_length = 0;
ALTER ROLE tor_app IN DATABASE tor_ci SET auto_explain.log_format = 'text';
SQL
  psql -X -qAt -v ON_ERROR_STOP=1 "$TEST_DATABASE_URL" -c \
    "SHOW auto_explain.log_min_duration; SHOW auto_explain.log_parameter_max_length" \
    > "$out/auto-explain-config.txt"
}
printf 'profile\tphase\ttrial\tstatus\telapsed_ms\n' > "$out/trials.tsv"
failed=0
run_trial() {
  local profile="$1" phase="$2" trial="$3" started start end result log raw stem
  reset_db "$profile"
  if [[ "$phase" == plan ]]; then enable_plans; fi
  stem="$profile-$phase-$trial"
  started="$(date -u +%Y-%m-%dT%H:%M:%S.%NZ)"
  start="$(date +%s%3N)"
  log="$out/$stem-test.log"
  result=0
  cargo test --locked -p tor-ads --test editorial_pg -- \
    --ignored --exact unavailable_and_duplicate_assignments_do_not_starve_the_next_eligible_book \
    --test-threads=1 --nocapture > "$log" 2>&1 || result=$?
  end="$(date +%s%3N)"
  if ! grep -Fxq 'running 1 test' "$log"; then result=98; fi
  printf '%s\t%s\t%s\t%s\t%s\n' "$profile" "$phase" "$trial" "$result" "$((end-start))" >> "$out/trials.tsv"
  if [[ "$result" != 0 ]]; then failed=1; fi
  # Keep raw synthetic database logs only in runner temp, not uploaded.
  raw="$(mktemp "$RUNNER_TEMP/editorial-pg-XXXXXX")"
  docker logs --since "$started" "$TOR_EDITORIAL_PG_CONTAINER" > "$raw" 2>&1
  python3 tools/editorial_timeout_diagnostic_report.py "$raw" "$out/$stem" "$phase" "$result" || failed=1
  rm -f "$raw"
  tail -n 8 "$log"
}
# Alternate profile order; fresh copy before every run. Baseline is instrumented
# with statement duration logging, not EXPLAIN ANALYZE. It includes setup time.
for trial in 1 2 3 4 5; do
  if (( trial % 2 == 1 )); then
    run_trial small timing "$trial"
    run_trial dense timing "$trial"
  else
    run_trial dense timing "$trial"
    run_trial small timing "$trial"
  fi
done
run_trial small plan 1
run_trial dense plan 1
cat "$out/trials.tsv"
git diff --exit-code
exit "$failed"
