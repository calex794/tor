#!/usr/bin/env bash
# S060 / #2159. Isolated scheduled/manual sample; never a ci-required or release receipt.
set -Eeuo pipefail

refuse() {
  echo 'REFUSE: SEO capacity requires an exact main SHA and isolated CI resources' >&2
  exit 2
}

admit() {
  [[ ${GITHUB_ACTIONS:-} == true && ${RUNNER_ENVIRONMENT:-} == github-hosted &&
     ${RUNNER_OS:-} == Linux && ${GITHUB_REPOSITORY:-} == calex794/tor &&
     ${GITHUB_WORKFLOW_REF:-} == calex794/tor/.github/workflows/tor-seo-capacity.yml@refs/heads/main &&
     ${GITHUB_REF:-} == refs/heads/main &&
     ${EXPECTED_SHA:-} =~ ^[0-9a-f]{40}$ && ${GITHUB_SHA:-} == "$EXPECTED_SHA" &&
     ${RUNNER_TEMP:-} =~ ^/[a-zA-Z0-9_./-]+$ && -d "$RUNNER_TEMP" &&
     ${PGHOST:-} == 127.0.0.1 && ${PGPORT:-} == 5432 &&
     ${PGUSER:-} == postgres && ${PGDATABASE:-} == postgres &&
     ${PGPASSWORD:-} == tor-ci-postgres &&
     ${TEST_DATABASE_URL:-} == postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci &&
     ${MIGRATOR_URL:-} == postgresql://tor_migrator:tor-ci-migrate@127.0.0.1:5432/tor_ci &&
     ${TOR_TEST_S3_ENDPOINT:-} == http://127.0.0.1:9000 &&
     ${TOR_TEST_S3_ACCESS_KEY:-} == tor-chapter-ci-user &&
     ${TOR_TEST_S3_SECRET_KEY:-} == tor-chapter-ci-secret-only &&
     ${TOR_INDEXNOW_ENABLED:-} == 0 && ${TOR_INDEXNOW_SEND_ENABLED:-} == 0 &&
     -z ${TOR_INDEXNOW_KEY:-} ]] || refuse
  case "${GITHUB_EVENT_NAME:-}:${SEO_CAPACITY_CHAPTERS:-}" in
    schedule:200000|schedule:1000000|workflow_dispatch:200000|workflow_dispatch:1000000|workflow_dispatch:5000000) ;;
    *) refuse ;;
  esac
  [[ "$(git rev-parse HEAD)" == "$EXPECTED_SHA" ]] || refuse
  git diff --quiet HEAD -- || refuse
}

snapshot() {
  local phase="$1"
  {
    printf 'phase=%s utc=%s sha=%s chapters=%s run=%s attempt=%s\n' \
      "$phase" "$(date -u +%FT%TZ)" "$EXPECTED_SHA" "$SEO_CAPACITY_CHAPTERS" \
      "${GITHUB_RUN_ID:-unknown}" "${GITHUB_RUN_ATTEMPT:-unknown}"
    printf 'cpu_threads='; nproc
    grep -E '^Mem(Total|Available):' /proc/meminfo
    df -Pk "$RUNNER_TEMP" "$PWD"
    rustc --version
    psql -XAt -c 'SHOW server_version' || true
    psql -XAt -c "SELECT pg_database_size('tor_test')" || true
    for path in "$RUNNER_TEMP/tor-paid-minio" "$RUNNER_TEMP/tor-ci-pg18-native"; do
      if [[ -d "$path" ]]; then timeout 30s du -sk "$path" || true; fi
    done
    # PG service accounting is separate from the Rust client RSS/CPU markers.
    for name in cpu.stat memory.current memory.peak; do
      path="/sys/fs/cgroup/system.slice/tor-ci-pg18.service/$name"
      if [[ -r "$path" ]]; then printf '%s\n' "$name"; cat "$path"; fi
    done
  } > "$evidence/$phase.txt" 2>&1
}

admit
case "${1:-}" in
  admit) echo 'SEO_CAPACITY_ADMISSION_OK'; exit 0 ;;
  run) ;;
  *) refuse ;;
esac
evidence="$RUNNER_TEMP/tor-seo-capacity"
mkdir -m 700 -- "$evidence"
# The preceding reviewed setup created a fresh hosted PG18 cluster and MinIO.
# Do not create or drop any arbitrary database; only rename the freshly migrated
# disposable database to the existing fixture's exact allowed name.
psql -XAt -v ON_ERROR_STOP=1 -c "SELECT current_setting('server_version_num')::integer / 10000 = 18 AND inet_server_addr()='127.0.0.1'::inet" | grep -qx t
psql -XAt -v ON_ERROR_STOP=1 -d tor_ci -c 'SELECT NOT EXISTS(SELECT 1 FROM chapters)' | grep -qx t
psql -X -v ON_ERROR_STOP=1 -c 'ALTER DATABASE tor_ci RENAME TO tor_test'
export TEST_DATABASE_URL="${TEST_DATABASE_URL%/tor_ci}/tor_test"
features=s3-free,s3-chapter-import,s3-covers
# Compile first so admission reports the remaining space, not an empty build disk.
cargo test --locked -p tor-web --features "$features" --test drop_04d_worker_pg_minio --no-run
snapshot before
trap 'rc=$?; snapshot after || true; exit "$rc"' EXIT
# Conservative free-space floors, not proven estimates of the eventual disk
# footprint. Review the smaller tier before choosing larger runner capacity.
case "$SEO_CAPACITY_CHAPTERS" in
  200000) minimum_gib=6 ;;
  1000000) minimum_gib=16 ;;
  5000000) minimum_gib=48 ;;
esac
available_kib=$(df -Pk "$RUNNER_TEMP" | awk 'END {print $4}')
[[ "$available_kib" =~ ^[0-9]+$ ]] || refuse
if (( available_kib < minimum_gib * 1024 * 1024 )); then
  printf 'SEO_CAPACITY_DISK_REFUSED available_kib=%s minimum_gib=%s\n' "$available_kib" "$minimum_gib" >&2
  exit 2
fi
# The weekly 200k tier exercises the real managed loop for ten minutes.
# Do not impose the extra run on ordinary CI or the larger resource tiers.
soak=0
if [[ "$SEO_CAPACITY_CHAPTERS" == 200000 ]]; then soak=1; fi
TOR_SEO_MANAGED_SOAK="$soak" TOR_SEO_SCALE_DISPOSABLE=1 TOR_DROP_LOAD_CHAPTERS="$SEO_CAPACITY_CHAPTERS" \
  cargo test --locked -p tor-web --features "$features" --test drop_04d_worker_pg_minio \
  drop_04d_100k_bounded_worker_import -- --exact --ignored --test-threads=1 --show-output \
  2>&1 | tee "$evidence/test.log"
batches=$(( SEO_CAPACITY_CHAPTERS / 500 ))
# Cargo's exit code alone is not evidence that the named ignored test ran.
grep -Exq "DROP04D_LOAD_PASS chapters=$SEO_CAPACITY_CHAPTERS batches=$batches seconds=[0-9]+[.][0-9]+" "$evidence/test.log"
grep -Eq "^AUTH_READ_SEO_LOAD_PASS catalog=$SEO_CAPACITY_CHAPTERS synthetic_dense=$SEO_CAPACITY_CHAPTERS real_deliveries=265 " "$evidence/test.log"
grep -Eq "^SEO_MIXED_SAMPLE rows=$SEO_CAPACITY_CHAPTERS verified=256 rate=[0-9]+[.][0-9]+ needed=[0-9]+[.][0-9]+$" "$evidence/test.log"
grep -Eq '^SEO_MIXED_LATENCY toc_baseline_p95_us=[0-9]+ toc_mixed_p95_us=[0-9]+ refresh_p95_us=[0-9]+$' "$evidence/test.log"
grep -Eq '^SEO_WORKER cycles=8 stored=[0-9]+ elapsed_us=[0-9]+$' "$evidence/test.log"
grep -Eq '^SEO_NEW_PUBLICATION first_cycle_us=[0-9]+$' "$evidence/test.log"
grep -Eq '^SEO_MOCK_INDEXNOW settled=32 elapsed_us=[0-9]+$' "$evidence/test.log"
if [[ "$soak" == 1 ]]; then
  grep -Eq '^SEO_MANAGED_SOAK_PASS seconds=600 elapsed_us=[0-9]+ proofs=[0-9]+ reader_rounds=[0-9]+ baseline_toc_p95_us=[0-9]+ before_toc_p95_us=[0-9]+ after_toc_p95_us=[0-9]+ baseline_http_p95_us=[0-9]+ before_http_p95_us=[0-9]+ after_http_p95_us=[0-9]+ publication_before_us=[0-9]+ publication_after_us=[0-9]+ killed_connections=[0-9]+ reconnect_us=[0-9]+$' "$evidence/test.log"
fi
printf 'SEO_CAPACITY_SAMPLE_PASS sha=%s chapters=%s\n' "$EXPECTED_SHA" "$SEO_CAPACITY_CHAPTERS" | tee "$evidence/sample-receipt.txt"
# This receipt certifies the fixture/sample, not sustained managed refresh
# or real search engine delivery. Keep it separate from required CI.
