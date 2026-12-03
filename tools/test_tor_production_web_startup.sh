#!/usr/bin/env bash
# S061: actual release executable, isolated PostgreSQL and local MinIO only.
# Never inherit operator configuration or access a live provider.
set -euo pipefail
expected_db='postgresql://tor_app:tor-obs09-app@127.0.0.1:5432/tor_ci'
[[ "${GITHUB_ACTIONS:-}" == true && "${TEST_DATABASE_URL:-}" == "$expected_db" &&
   -n "${RUNNER_TEMP:-}" && -d "$RUNNER_TEMP" ]] || {
  echo 'TOR_PRODUCTION_SMOKE_REFUSED: disposable CI only' >&2
  exit 2
}
log=$(mktemp "$RUNNER_TEMP/tor-production-startup.XXXXXXXX")
port=3098
pid=""
cleanup() {
  if [[ -n "$pid" ]]; then
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  fi
}
trap cleanup EXIT
# Actual release binary must start with the cover, free chapter and import
# buckets present. Paid and cover processing remain off; S023 is tested
# both explicitly stopped and automatic against an empty disposable queue.
fixture=(
  PATH="$PATH" HOME="$RUNNER_TEMP"
  DATABASE_URL="$expected_db" TOR_DEMO_MODE=0 TOR_AUTH_ENABLED=1
  TOR_LISTEN_ADDR="127.0.0.1:$port" TOR_PUBLIC_ORIGIN=https://example.invalid
  AWS_EC2_METADATA_DISABLED=true AWS_REGION=ru-central1
  AWS_ENDPOINT_URL_S3=http://127.0.0.1:9000
  AWS_ACCESS_KEY_ID=tor-cover-ci-user AWS_SECRET_ACCESS_KEY=tor-cover-ci-secret-only
  TOR_COVER_S3_BUCKET=tor-private-obs09-ci
  TOR_CHAPTER_IMPORT_S3_BUCKET=tor-private-cover-ci
  TOR_FREE_S3_BUCKET=tor-private-obs09-ci TOR_PAID_S3_BUCKET=tor-private-cover-ci
  TOR_COVER_WORKER_ENABLED=0 TOR_PAID_GRANTS_ENABLED=0
  TOR_CHAPTER_IMPORT_PACK_DIRECT_ENABLED=0
  TOR_PAID_AUTHOR_PUBLISH_ENABLED=0 TOR_PAID_AUTHOR_S3_ONLY_ENABLED=0
)
# Reproduce the first failed production-profile CI run. Require a named,
# secret-free error for a configured FREE bucket without the reader origin.
status=0
timeout 15s env -i "${fixture[@]}" TOR_CHAPTER_IMPORT_WORKER_ENABLED=0 \
  TOR_SCHEDULED_RELEASE_WORKER_ENABLED=0 TOR_GUEST_PREFIX_WORKER_ENABLED=0 \
  target/release/tor-web > "$log" 2>&1 || status=$?
if [[ "$status" != 1 ]] || ! grep -Fq 'Missing or invalid TOR_FREE_S3_PUBLIC_ORIGIN' "$log"; then
  tail -n 60 "$log" >&2
  echo 'TOR_PRODUCTION_SMOKE_REFUSED: missing origin was not diagnosed' >&2
  exit 1
fi
echo 'TOR_PRODUCTION_MISSING_FREE_ORIGIN_REFUSED'
# CI uses only the known loopback MinIO origin. Never guess the production URL.
start_ready() {
  env -i "${fixture[@]}" TOR_FREE_S3_PUBLIC_ORIGIN=http://127.0.0.1:9000 \
    "$@" target/release/tor-web > "$log" 2>&1 &
  pid=$!
  for attempt in $(seq 1 60); do
    if ! kill -0 "$pid" 2>/dev/null; then break; fi
    if [[ $(curl -fsS --max-time 2 "http://127.0.0.1:$port/readyz" 2>/dev/null || true) == ok ]]; then
      return 0
    fi
    sleep 1
  done
  # Only synthetic CI secrets and test data in this isolated process.
  tail -n 60 "$log" >&2
  echo 'TOR_PRODUCTION_SMOKE_REFUSED: full-feature release did not start' >&2
  exit 1
}
start_ready TOR_CHAPTER_IMPORT_WORKER_ENABLED=0 TOR_SCHEDULED_RELEASE_WORKER_ENABLED=0 \
  TOR_GUEST_PREFIX_WORKER_ENABLED=0
# Explicit emergency stop must override the new automatic default.
if grep -Fq 'TOR private cover worker enabled' "$log"; then
  echo 'TOR_PRODUCTION_SMOKE_REFUSED: cover worker ignored explicit stop' >&2
  exit 1
fi
curl -fsS --max-time 10 "http://127.0.0.1:$port/catalog" >/dev/null
login_html=$(curl -fsS --max-time 10 "http://127.0.0.1:$port/login")
[[ "$login_html" == *'name="csrf_token"'* ]]
if grep -Fq 'TOR S058 scheduled release worker enabled' "$log"; then
  echo 'TOR_PRODUCTION_SMOKE_REFUSED: S058 worker ignored explicit stop' >&2
  exit 1
fi
if grep -Fq 'TOR guest-prefix preparation worker enabled' "$log"; then
  echo 'TOR_PRODUCTION_SMOKE_REFUSED: guest-prefix worker ignored explicit stop' >&2
  exit 1
fi
if grep -Fq 'TOR private chapter import worker enabled' "$log"; then
  echo 'TOR_PRODUCTION_SMOKE_REFUSED: chapter import worker ignored explicit stop' >&2
  exit 1
fi
queue_route="http://127.0.0.1:$port/me/books/1/chapters/import-jobs/latest"
[[ $(curl -sS -o /dev/null -w '%{http_code}' "$queue_route") == 404 ]]
cleanup
pid=""
# An actual default-on process must never consume leftover fixtures.
[[ $(psql "$expected_db" -XAt -v ON_ERROR_STOP=1 -c \
  "SELECT NOT EXISTS(SELECT 1 FROM chapter_import_jobs WHERE status IN ('queued','running'))") == t ]]
# Refuse to consume retained due schedules during process acceptance.
[[ $(psql "$expected_db" -XAt -v ON_ERROR_STOP=1 -c \
  "SELECT NOT EXISTS(SELECT 1 FROM chapter_scheduled_releases WHERE status IN ('pending','claimed'))
     AND NOT EXISTS(SELECT 1 FROM book_delayed_publication_settings WHERE enabled)") == t ]]
# The projection worker is independent of the book's actual reading policy.
policy_before=$(psql "$expected_db" -XAt -v ON_ERROR_STOP=1 -c \
  "SELECT md5(COALESCE(string_agg(id::text || ':' || guest_read_mode || ':' ||
          guest_policy_revision::text, ',' ORDER BY id),'')) FROM books")
start_ready
grep -Fq 'TOR guest-prefix preparation worker enabled' "$log"
grep -Fq 'TOR S058 scheduled release worker enabled' "$log"
grep -Fq 'TOR S058 paid schedule release enabled=false' "$log"
grep -Fq 'TOR private chapter import worker enabled' "$log"
# The route now exists, but an unauthenticated caller is still refused.
[[ $(curl -sS -o /dev/null -w '%{http_code}' "$queue_route") == 401 ]]
policy_after=$(psql "$expected_db" -XAt -v ON_ERROR_STOP=1 -c \
  "SELECT md5(COALESCE(string_agg(id::text || ':' || guest_read_mode || ':' ||
          guest_policy_revision::text, ',' ORDER BY id),'')) FROM books")
[[ "$policy_before" == "$policy_after" ]]
echo 'TOR_PRODUCTION_GUEST_PREFIX_AUTO_AND_STOP_OK'
echo 'TOR_PRODUCTION_IMPORT_AUTO_AND_STOP_OK'
echo 'TOR_PRODUCTION_WEB_STARTUP_OK: PostgreSQL and configured S3 adapters'
