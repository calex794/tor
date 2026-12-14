#!/usr/bin/env bash
# Disposable CI only. No production cap, TTL, pruning or migration changes.
set -euo pipefail
[[ "$GITHUB_ACTIONS" == true && "$GITHUB_EVENT_NAME" == pull_request &&
   "$GITHUB_REPOSITORY" == calex794/tor &&
   "$GITHUB_HEAD_REF" == i/tor-flow-storage-capacity-01 &&
   "$PGHOST" == 127.0.0.1 && "$PGDATABASE" == postgres && "$PGUSER" == postgres &&
   "$TEST_DATABASE_URL" == postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci &&
   "$MIGRATOR_URL" == postgresql://tor_migrator:tor-load-ci-migrate@127.0.0.1:5432/tor_ci &&
   ( "$HOME_LOAD_BOOKS" == 100000 || "$HOME_LOAD_BOOKS" == 1000000 ) ]] || exit 1
app() { psql -X -qAt -v ON_ERROR_STOP=1 "$TEST_DATABASE_URL" "$@"; }
admin() { psql -X -qAt -v ON_ERROR_STOP=1 "$MIGRATOR_URL" "$@"; }
[[ "$(app -c 'SELECT current_database(),current_user')" == 'tor_ci|tor_app' ]]
out="$RUNNER_TEMP/tor-home-rank-sustained"
mkdir -p "$out"
git rev-parse HEAD > "$out/commit.txt"
nproc > "$out/cpus.txt"
free -h > "$out/memory.txt"
for ((start=1; start<=HOME_LOAD_BOOKS; start+=100000)); do
    end=$((start+99999))
    app -c "INSERT INTO books(id,source_identity,target_language,title,visibility,access_level)
       SELECT n,'ci:flow-cap:'||n,'ru','Flow capacity '||n,'public','basic'
       FROM generate_series($start,$end) n;"
done
admin -c 'ANALYZE books; ANALYZE book_recommendation_audiences;'
[[ "$(app -c 'SELECT count(*) FROM rec_materializable_books')" == "$HOME_LOAD_BOOKS" ]]
# Test target alone, actual repository functions, release optimizations.
cargo test --release -p tor-recommendations --test flow_storage_capacity_ci \
    -- --ignored --nocapture --test-threads=1 2>&1 | tee "$out/capacity.log"
git diff --exit-code
