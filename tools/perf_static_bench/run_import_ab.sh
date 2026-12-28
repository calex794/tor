#!/usr/bin/env bash
# Isolated same-runner, same-schema release binaries. No real S3 or VPS.
set -euo pipefail
export LC_ALL=C
# Destructive fixture setup is confined to the known disposable service.
test "$PGHOST" = 127.0.0.1
test "$PGUSER" = postgres
test "$PGDATABASE" = postgres
test "$TEST_DATABASE_URL" = 'postgresql://tor_app:perf-ab-app@127.0.0.1:5432/tor_ci'
test "$MIGRATOR_URL" = 'postgresql://tor_migrator:perf-ab-migrator@127.0.0.1:5432/tor_ci'
[[ "$PG_CONTAINER" =~ ^[0-9a-f]{64}$ ]]
test "$(docker inspect -f '{{.Config.Image}}' "$PG_CONTAINER")" = postgres:18
test "$(docker port "$PG_CONTAINER" 5432/tcp | head -n 1 | awk -F: '{print $NF}')" = 5432
root="$RUNNER_TEMP/perf-static-ab"
mkdir -p "$root/report"
cd "$GITHUB_WORKSPACE/baseline"
export CARGO_TARGET_DIR="$root/target"
export CARGO_INCREMENTAL=0

test "$(git rev-parse HEAD)" = "$BASE_SHA"
test "$(git -C "$GITHUB_WORKSPACE/finalization" rev-parse HEAD)" = "$FINAL_SHA"
test "$(git -C "$GITHUB_WORKSPACE/reservation" rev-parse HEAD)" = "$RESERVE_SHA"
path=crates/books/tests/perf_static_import_ab.rs
cp "$GITHUB_WORKSPACE/tools/perf_static_bench/import_ab.rs" "$path"
rustfmt --edition 2021 --check "$path"
build_variant() {
  local variant="$1"
  cargo test --release --locked -p tor-books --test perf_static_import_ab \
    --no-run --message-format=json > "$root/$variant-build.jsonl"
  python3 - "$root" "$variant" <<'PY'
import json
import shutil
import sys
from pathlib import Path
root, variant = Path(sys.argv[1]), sys.argv[2]
executables = []
for line in (root / f"{variant}-build.jsonl").read_text().splitlines():
    record = json.loads(line)
    if (record.get("reason") == "compiler-artifact"
        and record.get("target", {}).get("name") == "perf_static_import_ab"
        and record.get("executable")):
        executables.append(record["executable"])
assert len(executables) == 1, executables
shutil.copy2(executables[0], root / variant)
PY
}
build_variant baseline
for name in batch reserve_import; do
  src=crates/books/src/repositories/free_s3_publish/$name.rs
  if [[ "$name" == batch ]]; then variant=finalization; else variant=reservation; fi
  cp "$GITHUB_WORKSPACE/$variant/$src" "$src"
done
test "$(git diff --name-only)" = "$(printf '%s\n' \
  crates/books/src/repositories/free_s3_publish/batch.rs \
  crates/books/src/repositories/free_s3_publish/reserve_import.rs)"
git diff --exit-code -- Cargo.lock
build_variant optimized
sha256sum "$root/baseline" "$root/optimized" "$path" > "$root/report/sha256.txt"
printf 'base=%s\nfinalization=%s\nreservation=%s\n' "$BASE_SHA" "$FINAL_SHA" "$RESERVE_SHA" > "$root/report/revisions.txt"
rustc -Vv >> "$root/report/revisions.txt"
lscpu > "$root/report/runner-cpu.txt"

# The disposable service shares one schema and PG version between variants.
# Enable top-level statement statistics; no SQL text from any real workload.
docker exec "$PG_CONTAINER" psql -U postgres -d postgres -v ON_ERROR_STOP=1 \
  -c "ALTER SYSTEM SET shared_preload_libraries='pg_stat_statements'"
docker restart "$PG_CONTAINER" >/dev/null
for attempt in $(seq 1 60); do
  if psql -X -Atqc "SELECT 1" >/dev/null 2>&1; then break; fi
  sleep 1
done
psql -X -v ON_ERROR_STOP=1 -c "SELECT version()" > "$root/report/postgres-version.txt"
psql -X -v ON_ERROR_STOP=1 <<'SQL'
CREATE ROLE tor_migrator LOGIN PASSWORD 'perf-ab-migrator';
CREATE ROLE tor_app LOGIN PASSWORD 'perf-ab-app';
CREATE DATABASE tor_ci OWNER tor_migrator;
SQL
psql -X -v ON_ERROR_STOP=1 -d tor_ci <<'SQL'
REVOKE ALL ON DATABASE tor_ci FROM PUBLIC;
GRANT CONNECT ON DATABASE tor_ci TO tor_app;
REVOKE CREATE ON SCHEMA public FROM PUBLIC;
GRANT USAGE ON SCHEMA public TO tor_app;
ALTER DEFAULT PRIVILEGES FOR ROLE tor_migrator IN SCHEMA public
  GRANT SELECT,INSERT,UPDATE,DELETE ON TABLES TO tor_app;
ALTER DEFAULT PRIVILEGES FOR ROLE tor_migrator IN SCHEMA public
  GRANT USAGE,SELECT ON SEQUENCES TO tor_app;
CREATE EXTENSION pg_stat_statements;
SQL
DATABASE_URL="$MIGRATOR_URL" cargo run --release --locked -p tor-migrations --bin tor-migrate
psql -X -v ON_ERROR_STOP=1 -c "ALTER DATABASE tor_ci RENAME TO tor_ci_seed"

sample_pg() {
  docker exec "$PG_CONTAINER" sh -ec \
    'awk "/^usage_usec / {print \$2}" /sys/fs/cgroup/cpu.stat; cat /sys/fs/cgroup/memory.current'
}
trial_run() {
  local n="$1" trial="$2" variant="$3" folder="$root/report/$1-$2-$3"
  mkdir -p "$folder"
  psql -X -v ON_ERROR_STOP=1 -c 'DROP DATABASE IF EXISTS tor_ci WITH (FORCE)' >/dev/null
  psql -X -v ON_ERROR_STOP=1 -c 'CREATE DATABASE tor_ci OWNER tor_migrator TEMPLATE tor_ci_seed' >/dev/null
  # Database-level ACL is not copied by CREATE DATABASE TEMPLATE.
  psql -X -v ON_ERROR_STOP=1 -c 'REVOKE ALL ON DATABASE tor_ci FROM PUBLIC' \
    -c 'GRANT CONNECT ON DATABASE tor_ci TO tor_app' >/dev/null
  psql -X -v ON_ERROR_STOP=1 -d tor_ci -c 'SELECT pg_stat_statements_reset()' >/dev/null
  mapfile -t before < <(sample_pg)
  test "${#before[@]}" -eq 2
  local rc=0
  PERF_AB_CHAPTERS="$n" /usr/bin/time -f 'user_s=%U\nsystem_s=%S\nrss_kib=%M' \
    -o "$folder/process.txt" "$root/$variant" --ignored --exact import_ab \
    --test-threads=1 --nocapture > "$folder/test.log" 2>&1 || rc=$?
  cat "$folder/test.log"
  test "$rc" -eq 0
  mapfile -t after < <(sample_pg)
  test "${#after[@]}" -eq 2
  printf '%s %s %s\n' "$((after[0]-before[0]))" "${before[1]}" "${after[1]}" > "$folder/pg-resource.txt"
  psql -X -At -v ON_ERROR_STOP=1 -d tor_ci > "$folder/pg.json" <<'SQL'
SELECT coalesce(json_agg(json_build_object(
  'query', query, 'calls', calls, 'total_exec_time', total_exec_time
) ORDER BY query), '[]'::json)
FROM pg_stat_statements
WHERE userid=(SELECT oid FROM pg_roles WHERE rolname='tor_app')
  AND dbid=(SELECT oid FROM pg_database WHERE datname=current_database())
  AND toplevel;
SQL
}

# Four paired trials per size, alternating order AB/BA/AB/BA.
# Each individual run uses a fresh database cloned from the same template.
for n in 1 100 500; do
  for trial in 1 2 3 4; do
    if (( trial % 2 == 1 )); then order=(baseline optimized); else order=(optimized baseline); fi
    for variant in "${order[@]}"; do trial_run "$n" "$trial" "$variant"; done
  done
done
python3 "$GITHUB_WORKSPACE/tools/perf_static_bench/report.py" "$root/report" \
  | tee -a "$GITHUB_STEP_SUMMARY"
