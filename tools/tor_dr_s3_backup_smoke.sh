#!/usr/bin/env bash
# I-11/S061: independently stored ENCRYPTED PG18 backup -> clean restore.
# CI-only. The S3-compatible vault is a separate MinIO process on loopback,
# not a production/off-site durability guarantee.
set -Eeuo pipefail

if [[ "${GITHUB_ACTIONS:-}" != true ||
      "${PGHOST:-}" != 127.0.0.1 ||
      "${PGUSER:-}" != postgres ||
      "${PGDATABASE:-}" != postgres ||
      "${TEST_DATABASE_URL:-}" != 'postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci' ||
      "${MIGRATOR_URL:-}" != 'postgresql://tor_migrator:tor-ci-migrate@127.0.0.1:5432/tor_ci' ||
      "${TOR_DR_S3_ENDPOINT:-}" != http://127.0.0.1:9010 ||
      "${TOR_DR_S3_ACCESS_KEY:-}" != tor-dr-ci-user ||
      "${TOR_DR_S3_SECRET_KEY:-}" != tor-dr-ci-secret-only ]]; then
  echo 'REFUSE: I-11 S3 restore drill requires isolated CI PostgreSQL and MinIO' >&2
  exit 2
fi
: "${PGPASSWORD:?missing disposable CI PG admin password}"
: "${RUNNER_TEMP:?missing disposable CI work directory}"
: "${GITHUB_SHA:?missing exact CI source SHA}"
source tools/drop07_pack_restore_ci.sh
source tools/d001_single_restore_ci.sh

binary="${TOR_DR_WEB_BINARY:-./target/debug/tor-web}"
bucket=tor-private-backup-ci
object="backup/${GITHUB_SHA:0:12}/pg18.dump.aesgcm"
endpoint="$TOR_DR_S3_ENDPOINT"
work="$(mktemp -d "$RUNNER_TEMP/tor-dr-vault.XXXXXXXX")"
chmod 700 "$work"
restore_db=tor_offsite_restore_ci
restored_url='postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_offsite_restore_ci'
base=http://127.0.0.1:3095
web_pid=""
created=0

admin() { psql -X -v ON_ERROR_STOP=1 -q -d postgres "$@"; }
s3() {
  curl --silent --show-error --fail --max-time 30 \
    --aws-sigv4 'aws:amz:us-east-1:s3' \
    --user "$TOR_DR_S3_ACCESS_KEY:$TOR_DR_S3_SECRET_KEY" "$@"
}

cleanup() {
  local status=$?
  trap - EXIT
  if [[ -n "$web_pid" ]]; then
    kill "$web_pid" 2>/dev/null || true
    wait "$web_pid" 2>/dev/null || true
  fi
  if ((created)); then
    admin -c "DROP DATABASE $restore_db WITH (FORCE)" >/dev/null || status=1
  fi
  # No artifact uploads: all plaintext and ciphertext are CI fixture only.
  rm -rf -- "$work/pack-fixture" "$work/single-fixture" "$work/s334-minio"
  rm -f -- "$work"/*
  rmdir -- "$work" || status=1
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

[[ -x "$binary" ]] || { echo 'FAIL: TOR binary not built' >&2; exit 1; }
curl --help all | grep -q -- '--aws-sigv4' || {
  echo 'FAIL: curl with AWS Signature V4 support required' >&2
  exit 1
}
if admin -At -c "SELECT 1 FROM pg_database WHERE datname='$restore_db'" | grep -qx 1; then
  echo 'REFUSE: separate restore database already exists' >&2
  exit 1
fi
if curl -fsS --max-time 2 "$base/healthz" >/dev/null 2>&1; then
  echo 'REFUSE: restore web port already in use' >&2
  exit 1
fi

# A committed public and a private row must BOTH survive the backup.
psql "$TEST_DATABASE_URL" -X -v ON_ERROR_STOP=1 -q <<'SQL'
INSERT INTO books(source_identity,target_language,title,visibility,access_level)
VALUES('ci:dr:public','ru','TOR Independent Backup Test','public','basic')
ON CONFLICT(source_identity,target_language) DO NOTHING;
INSERT INTO books(source_identity,target_language,title,visibility)
VALUES('ci:dr:hidden','ru','TOR Private Backup Test','draft')
ON CONFLICT(source_identity,target_language) DO NOTHING;
SQL
drop07_seed_pack "$work/pack-fixture"
d001_single_seed "$work/single-fixture"
# Archive and verify the exact historical file before sealing the fixture.
# The encrypted database dump below must contain the committed closure.
s3 --request PUT --output /dev/null "$endpoint/$bucket"
d001_single_archive "$work/single-fixture" "$endpoint/$bucket"
d001_single_seal_fixture "$work/single-fixture" "$endpoint/$bucket"
FND05_COVER_MANIFEST_SHA="$work/cover-manifest.sha256" \
  cargo test -p tor-web --features s3-covers --test fnd05_restored_cover_pg_s3 seed_active_cover_backup \
    -- --exact --ignored --test-threads=1
[[ -s "$work/cover-manifest.sha256" ]]
# Reuse the existing I-11 historical paid V1/V2 fixture in this separate
# disposable sealed-restore lane (no real purchase or payment claimed here).
psql "$TEST_DATABASE_URL" -X -q -v ON_ERROR_STOP=1 <<'SQL'
INSERT INTO books(source_identity,target_language,title,visibility,access_level)
VALUES('ci:i11:backup-public','ru','I11 historical paid restore','public','basic');
SQL
psql "$TEST_DATABASE_URL" -X -q -v ON_ERROR_STOP=1 -f tools/i11_seed_paid_restore.sql
# RECOVERY-10a: real D-08 checkout including idempotent replay, buyer
# wallet debit and immutable platform/creator postings. No mock ledger.
cargo test -p tor-commerce --test d08_finance_pg d_08_single_purchase_posts_exact_credit_and_hold_once \
  -- --ignored --exact --test-threads=1
# Actual D-06 purchase, approved refund, idempotent approval and old-right denial.
cargo test -p tor-commerce --test slices_pg d06_refund_approval::d_06_refund_approve_atomically_returns_wallet_and_reverses_20_80_split \
  -- --ignored --exact --test-threads=1
# RECOVERY-10e-c1: use the actual S334 purchase seed in this same database.
# A separate loopback source MinIO is destroyed before PITR. The vault keeps
# only ciphertext, never the independent synthetic KEKs or session fixture.
s334_seed_and_archive() (
  umask 077
  export TOR_TEST_S3_ENDPOINT=http://127.0.0.1:9000
  export TOR_TEST_S3_ACCESS_KEY=tor-chapter-ci-user
  export TOR_TEST_S3_SECRET_KEY=tor-chapter-ci-secret-only
  export TOR_CONTENT_KEK_V1=''
  export RUNNER_TEMP="$work"
  if curl --noproxy '*' -fsS --max-time 2 "$TOR_TEST_S3_ENDPOINT/minio/health/ready" >/dev/null 2>&1; then
    echo 'REFUSE: S334 source MinIO port already in use' >&2
    exit 1
  fi
  mkdir -m 700 "$work/s334-minio" "$work/s334-minio/home" "$work/s334-minio/data"
  release=minio.linux-amd64.RELEASE.2025-09-07T16-13-09Z
  HOME="$work/s334-minio/home" MINIO_ROOT_USER="$TOR_TEST_S3_ACCESS_KEY" MINIO_ROOT_PASSWORD="$TOR_TEST_S3_SECRET_KEY" \
    MINIO_BROWSER=off MINIO_UPDATE=off "$work/../$release" server "$work/s334-minio/data" \
    --address 127.0.0.1:9000 --console-address 127.0.0.1:9001 \
    >"$work/s334-minio.log" 2>&1 &
  source_pid=$!
  trap 'kill "$source_pid" 2>/dev/null || true; wait "$source_pid" 2>/dev/null || true' EXIT
  ready=false
  for attempt in $(seq 1 60); do
    kill -0 "$source_pid" 2>/dev/null || exit 1
    if curl --noproxy '*' -fsS --max-time 2 "$TOR_TEST_S3_ENDPOINT/minio/health/ready" >/dev/null 2>&1; then
      ready=true
      break
    fi
    sleep 0.5
  done
  [[ $ready == true ]]
  openssl rand -out "$work/s334-content-kek.bin" 32
  openssl rand -out "$work/s334-content-kek-v2.bin" 32
  [[ $(wc -c <"$work/s334-content-kek.bin") == 32 && $(wc -c <"$work/s334-content-kek-v2.bin") == 32 ]]
  ! cmp -s "$work/s334-content-kek.bin" "$work/s334-content-kek-v2.bin"
  if ! cargo test -p tor-web --features s3-paid --test s334_paid_restore_pg_s3 \
      s3_34_seed_paid_v1_and_publish_v2 -- --ignored --exact --test-threads=1 \
      >"$work/s334-seed.log" 2>&1; then
    echo 'I11_S334_SHARED_SEED_FAILED' >&2
    exit 1
  fi
  [[ -s "$work/s334-state.json" ]]
  source_s3() {
    curl --noproxy '*' --silent --show-error --max-time 30 \
      --aws-sigv4 'aws:amz:us-east-1:s3' \
      --user "$TOR_TEST_S3_ACCESS_KEY:$TOR_TEST_S3_SECRET_KEY" "$@"
  }
  for edition in v1 v2; do
    case "$edition" in
      v1) id=f0c0e034-2026-4034-8034-000000000134 ;;
      v2) id=f0c0e034-2026-4034-8034-000000000234 ;;
    esac
    key="private/chapter-versions/$id.enc"
    digest=$(psql "$TEST_DATABASE_URL" -XAtq -v ON_ERROR_STOP=1 \
      -c "SELECT encode(sha256_ciphertext,'hex') FROM storage_objects WHERE id='$id'::uuid AND state='attached' AND kek_id='content-kek-$edition'")
    [[ $digest =~ ^[0-9a-f]{64}$ ]]
    original="$TOR_TEST_S3_ENDPOINT/tor-private-chapter-ci/$key"
    archived="$endpoint/$bucket/s334/$key"
    source_s3 --fail --output "$work/s334-source.enc" "$original"
    [[ $(sha256sum "$work/s334-source.enc" | cut -d ' ' -f 1) == "$digest" ]]
    s3 --noproxy '*' --upload-file "$work/s334-source.enc" \
      --header 'If-None-Match: *' --header 'Content-Type: application/octet-stream' \
      --output /dev/null "$archived"
    [[ $(curl --noproxy '*' -sS --max-time 5 -o /dev/null -w '%{http_code}' "$archived") == 403 ]]
    source_s3 --fail --request DELETE --output /dev/null "$original"
    [[ $(source_s3 --output /dev/null --write-out '%{http_code}' "$original") == 404 ]]
    rm -- "$work/s334-source.enc"
    s3 --noproxy '*' --output "$work/s334-$edition.enc" "$archived"
    [[ $(sha256sum "$work/s334-$edition.enc" | cut -d ' ' -f 1) == "$digest" ]]
  done
)
s334_seed_and_archive
echo 'I11_S334_SHARED_CIPHERTEXT_ARCHIVE_OK'
finance_snapshot() {
  psql "$1" -X -q -A -t -v ON_ERROR_STOP=1 -f tools/i11_finance_restore_facts.sql \
    -f tools/i11_s334_paid_recovery_facts.sql
}
source_finance="$(finance_snapshot "$TEST_DATABASE_URL")"
[[ -n "$source_finance" ]] || {
  echo 'FAIL: source finance witness empty' >&2
  exit 1
}
history="$(psql "$MIGRATOR_URL" -X -A -t -v ON_ERROR_STOP=1 \
  -c 'SELECT concat(count(*), chr(58), max(version)) FROM _sqlx_migrations WHERE success')"
[[ "$history" =~ ^[1-9][0-9]*:[0-9]+$ ]] || {
  echo 'FAIL: SQLx migration history unavailable' >&2
  exit 1
}

docker run --rm --network host \
  --user "$(id -u):$(id -g)" \
  -e PGPASSWORD=tor-ci-migrate \
  -v "$work:/work:rw" postgres:18 \
  pg_dump --host=127.0.0.1 --port=5432 --username=tor_migrator \
  --dbname=tor_ci --format=custom --no-owner --file=/work/source.dump
[[ -s "$work/source.dump" ]] || {
  echo 'FAIL: no PostgreSQL 18 archive' >&2
  exit 1
}
docker run --rm --user "$(id -u):$(id -g)" \
  -v "$work:/work:ro" postgres:18 \
  pg_restore --list /work/source.dump >"$work/catalog.txt"
grep -q '_sqlx_migrations' "$work/catalog.txt"

node tools/tor_dr_archive_crypto.cjs new-key "$work/offline.key"
node tools/tor_dr_archive_crypto.cjs seal "$work/offline.key" \
  "$work/source.dump" "$work/archive.enc"
digest="$(sha256sum "$work/archive.enc" | cut -d ' ' -f 1)"
[[ "$digest" =~ ^[a-f0-9]{64}$ ]]
drop07_archive_pack "$work/pack-fixture" "$endpoint/$bucket"
s3 --upload-file "$work/archive.enc" \
  --header 'If-None-Match: *' \
  --header 'Content-Type: application/octet-stream' \
  --output /dev/null "$endpoint/$bucket/$object"

anon_code="$(curl --silent --max-time 5 --output /dev/null \
  --write-out '%{http_code}' "$endpoint/$bucket/$object")"
[[ "$anon_code" == 403 ]] || {
  echo 'FAIL: anonymous S3 backup archive is not private' >&2
  exit 1
}
missing_code="$(curl --silent --max-time 5 --output /dev/null \
  --write-out '%{http_code}' --aws-sigv4 'aws:amz:us-east-1:s3' \
  --user "$TOR_DR_S3_ACCESS_KEY:$TOR_DR_S3_SECRET_KEY" \
  "$endpoint/$bucket/backup/absent.dump.aesgcm")"
[[ "$missing_code" == 404 ]] || {
  echo 'FAIL: missing S3 archive must not masquerade as successful recovery' >&2
  exit 1
}

# Remove BOTH local copies. The next stage can only recover bytes from S3;
# the independent recovery key is intentionally NOT uploaded to S3/PG.
rm -f -- "$work/source.dump" "$work/archive.enc"
s3 --output "$work/downloaded.enc" "$endpoint/$bucket/$object"
[[ "$(sha256sum "$work/downloaded.enc" | cut -d ' ' -f 1)" == "$digest" ]] || {
  echo 'FAIL: recovered S3 object digest changed' >&2
  exit 1
}

node tools/tor_dr_archive_crypto.cjs new-key "$work/wrong.key"
if node tools/tor_dr_archive_crypto.cjs open "$work/wrong.key" \
    "$work/downloaded.enc" "$work/wrong.dump"; then
  echo 'FAIL: wrong recovery key unexpectedly decrypted PG dump' >&2
  exit 1
fi
[[ ! -e "$work/wrong.dump" ]]
node tools/tor_dr_archive_crypto.cjs damage \
  "$work/downloaded.enc" "$work/corrupt.enc"
if node tools/tor_dr_archive_crypto.cjs open "$work/offline.key" \
    "$work/corrupt.enc" "$work/corrupt.dump"; then
  echo 'FAIL: tampered S3 backup unexpectedly decrypted' >&2
  exit 1
fi
[[ ! -e "$work/corrupt.dump" ]]
node tools/tor_dr_archive_crypto.cjs open "$work/offline.key" \
  "$work/downloaded.enc" "$work/restored.dump"
echo 'I11_PRIVATE_S3_ENCRYPTED_BACKUP_VERIFIED'

admin -c "CREATE DATABASE $restore_db OWNER tor_migrator" >/dev/null
created=1
admin -c "GRANT CONNECT ON DATABASE $restore_db TO tor_app" >/dev/null
docker run --rm --network host \
  --user "$(id -u):$(id -g)" -e PGPASSWORD=tor-ci-migrate \
  -v "$work:/work:ro" postgres:18 \
  pg_restore --host=127.0.0.1 --port=5432 --username=tor_migrator \
  --dbname="$restore_db" --no-owner --exit-on-error /work/restored.dump

restored_history="$(psql "$restored_url" -X -A -t -v ON_ERROR_STOP=1 \
  -c 'SELECT concat(count(*), chr(58), max(version)) FROM _sqlx_migrations WHERE success')"
[[ "$history" == "$restored_history" ]] || {
  echo 'FAIL: restored schema history differs' >&2
  exit 1
}
if psql "$restored_url" -X -v ON_ERROR_STOP=1 \
  -c 'CREATE TABLE public.forbidden_dr_ddl (x integer)' >/dev/null 2>&1; then
  echo 'FAIL: restored tor_app is permitted to write schema' >&2
  exit 1
fi
pub_id="$(psql "$restored_url" -X -A -t -v ON_ERROR_STOP=1 \
  -c "SELECT id FROM books WHERE source_identity='ci:dr:public' AND visibility='public'")"
hidden_id="$(psql "$restored_url" -X -A -t -v ON_ERROR_STOP=1 \
  -c "SELECT id FROM books WHERE source_identity='ci:dr:hidden' AND visibility='draft'")"
[[ "$pub_id" =~ ^[0-9]+$ && "$hidden_id" =~ ^[0-9]+$ ]]
restored_finance="$(finance_snapshot "$restored_url")"
[[ -n "$restored_finance" && "$restored_finance" == "$source_finance" ]] || {
  echo 'FAIL: restored buyer wallet or immutable financial evidence differs' >&2
  exit 1
}
echo 'I11_RESTORED_CHECKOUT_FINANCE_OK'
echo 'I11_RESTORED_REFUND_FINANCE_REVOCATION_OK'
echo 'I11_RESTORED_HISTORICAL_RIGHTS_DB_OK'
drop07_verify_restored_pack "$work/pack-fixture" "$endpoint/$bucket" "$restored_url"
d001_single_verify_restore "$work/single-fixture" "$endpoint/$bucket" "$restored_url"
FND05_COVER_MANIFEST_SHA="$work/cover-manifest.sha256" \
  FND05_RESTORED_DATABASE_URL="$restored_url" \
  cargo test -p tor-web --features s3-covers --test fnd05_restored_cover_pg_s3 verify_restored_active_cover \
    -- --exact --ignored --test-threads=1 --show-output | tee "$work/cover-restore.log"
grep -Fxq 'FND05_RESTORED_ACTIVE_COVER_HTTP_OK' "$work/cover-restore.log"

TOR_DEMO_MODE=0 TOR_AUTH_ENABLED=1 \
  TOR_PUBLIC_ORIGIN="$base" TOR_LISTEN_ADDR=127.0.0.1:3095 \
  TOR_COVER_WORKER_ENABLED=0 DATABASE_URL="$restored_url" \
  "$binary" >"$work/tor-web.log" 2>&1 &
web_pid=$!
healthy=0
for attempt in $(seq 1 50); do
  if curl -fsS --max-time 2 "$base/readyz" 2>/dev/null | grep -qx ok; then
    healthy=1
    break
  fi
  if ! kill -0 "$web_pid" 2>/dev/null; then break; fi
  sleep 1
done
if [[ "$healthy" != 1 ]]; then
  echo 'FAIL: TOR could not start on remotely restored PostgreSQL' >&2
  tail -n 25 "$work/tor-web.log" >&2
  exit 1
fi
page="$(curl --fail --silent --show-error --max-time 5 "$base/books/$pub_id")"
[[ "$page" == *'TOR Independent Backup Test'* ]] || {
  echo 'FAIL: restored book missing from true HTTP response' >&2
  exit 1
}
private_code="$(curl --silent --max-time 5 --output /dev/null \
  --write-out '%{http_code}' "$base/books/$hidden_id")"
[[ "$private_code" == 404 ]] || {
  echo 'FAIL: restored private book became public' >&2
  exit 1
}
[[ "$(finance_snapshot "$TEST_DATABASE_URL")" == "$source_finance" ]] || {
  echo 'FAIL: independent restore mutated source finance evidence' >&2
  exit 1
}
echo 'I11_S3_PG18_RESTORED_AXUM_ACL_OK'

# Re-fetch backup objects after the existing destructive negative PACK test.
# Recheck against the retained independent manifest and restored SQL receipts.
for key in "$drop07_stem.zst" "$drop07_stem.manifest.json"; do
  s3 --output "$work/pack-fixture/restored/$key" "$endpoint/$bucket/objects/$key"
done
python3 tools/drop_verify_restore_receipts.py \
  --manifest "$work/pack-fixture/retained.json" \
  --expected-manifest-sha256 "$(cat "$work/pack-fixture/manifest-digest")" \
  --restored-pack-root "$work/pack-fixture/restored" <"$work/pack-fixture/receipts.csv"
install -m 600 "$work/pack-fixture/restored/$drop07_stem.zst" "$work/pack.zst"
install -m 600 "$work/pack-fixture/restored/$drop07_stem.manifest.json" "$work/pack.manifest.json"
install -m 600 "$work/pack-fixture/rights.json" "$work/rights.json"
# The exact Cargo test target used for logical restore, stripped for transport.
reader_test="$(cargo test -p tor-web --features s3-free --test fnd05_restored_free_rights_pg_s3 \
  --no-run --message-format=json | python3 -c '
import json, sys
paths = [event["executable"] for event in map(json.loads, sys.stdin)
         if event.get("reason") == "compiler-artifact"
         and event.get("target", {}).get("name") == "fnd05_restored_free_rights_pg_s3"
         and event.get("executable")]
assert len(paths) == 1
print(paths[0])
')"
strip --strip-debug -o "$work/http-reader-test" "$reader_test"
chmod 700 "$work/http-reader-test"
# Transport the existing paid test binary, not a second implementation.
paid_test="$(cargo test -p tor-web --features s3-paid --test s334_paid_restore_pg_s3 \
  --no-run --message-format=json | python3 -c '
import json, sys
paths = [event["executable"] for event in map(json.loads, sys.stdin)
         if event.get("reason") == "compiler-artifact"
         and event.get("target", {}).get("name") == "s334_paid_restore_pg_s3"
         and event.get("executable")]
assert len(paths) == 1
print(paths[0])
')"
strip --strip-debug -o "$work/paid-http-test" "$paid_test"
chmod 700 "$work/paid-http-test"
# The existing sealed-remote-copy job also proves WAL replay, not only pg_dump.
# This independent sandbox has no ports, host bind mounts or runtime network.
finance_sha256="$(printf '%s' "$source_finance" | sha256sum | cut -d ' ' -f 1)"
python3 tools/i11_pitr_drill.py --fixture-dump "$work/restored.dump" \
  --finance-sha256 "$finance_sha256"
echo 'I11_S334_SHARED_WAL_SNAPSHOT_OK'
