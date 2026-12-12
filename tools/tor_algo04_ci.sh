#!/usr/bin/env bash
# Evidence only. Never merge this branch or use live PG.
set -euo pipefail
[[ "$GITHUB_ACTIONS" == true && "$GITHUB_EVENT_NAME" == pull_request &&
   "$GITHUB_REPOSITORY" == calex794/tor &&
   "$GITHUB_HEAD_REF" == i/tor-algo04-shared-candidates &&
   "$PGHOST" == 127.0.0.1 && "${PGPORT:-5432}" == 5432 &&
   "$PGDATABASE" == postgres && "$PGUSER" == postgres &&
   "$PGPASSWORD" == isolated-ci-only &&
   "$TEST_DATABASE_URL" == postgresql://tor_app:isolated-app@127.0.0.1:5432/tor_ci &&
   "$MIGRATOR_URL" == postgresql://tor_migrator:isolated-migrate@127.0.0.1:5432/tor_ci &&
   "$TOR_EDITORIAL_PG_CONTAINER" =~ ^[0-9a-f]{12,64}$ ]] ||
  { echo "Refusing non-isolated algorithm experiment" >&2; exit 1; }
out="$RUNNER_TEMP/tor-algo04"
mkdir -p "$out"
git rev-parse HEAD > "$out/commit.txt"
docker inspect --format '{{.Config.Image}} {{.HostConfig.ShmSize}} {{.Image}}' "$TOR_EDITORIAL_PG_CONTAINER" > "$out/postgres-container.txt"
nproc > "$out/cpu-count.txt"
python3 -m py_compile tools/tor_algo04/arena.py tools/tor_algo04/load_runner.py tools/tor_algo04/cache.py tools/tor_algo04/concurrency_runner.py tools/tor_algo04/key_cache.py tools/tor_algo04/key_runner.py tools/tor_algo04/mass_runner.py
bash tools/ci_prepare_isolated_pg.sh
DATABASE_URL="$MIGRATOR_URL" cargo run --locked -p tor-migrations --bin tor-migrate
DATABASE_URL="$MIGRATOR_URL" cargo run --locked -p tor-migrations --bin tor-migrate
python3 tools/tor_algo04/mass_runner.py
git diff --exit-code
