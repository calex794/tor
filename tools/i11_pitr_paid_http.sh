#!/usr/bin/env bash
# Physical PAID recovery: fixed synthetic fixtures in the isolated container.
set -Eeuo pipefail
umask 077
[[ $# == 1 && $1 =~ ^/tmp/tor-i11-pitr\.[A-Za-z0-9]{8}$ ]] || exit 2
[[ ${TOR_I11_DISPOSABLE_CONTAINER:-} == yes && -f /.dockerenv && $(id -u) != 0 ]] || exit 2
[[ ${TOR_I11_FINANCE_SHA256:-} =~ ^[0-9a-f]{64}$ ]] || exit 2
work=$1
export RUNNER_TEMP="$work" GITHUB_ACTIONS=true
export TOR_TEST_S3_ENDPOINT=http://127.0.0.1:9000
export TOR_TEST_S3_ACCESS_KEY=tor-chapter-ci-user
export TOR_TEST_S3_SECRET_KEY=tor-chapter-ci-secret-only
export S334_PHYSICAL_DATABASE_URL=postgresql://tor_app@127.0.0.1:15436/tor_ci
export TOR_CONTENT_KEK_V1=''
[[ -s "$work/s334-state.json" && $(wc -c <"$work/s334-content-kek.bin") == 32 &&
   $(wc -c <"$work/s334-content-kek-v2.bin") == 32 ]]
! cmp -s "$work/s334-content-kek.bin" "$work/s334-content-kek-v2.bin"
node -e 'if (Number(process.versions.node.split(".")[0]) < 20) process.exit(1)'
psql_paid() { psql "$S334_PHYSICAL_DATABASE_URL" -XAtq -v ON_ERROR_STOP=1 "$@"; }
[[ $(psql_paid -c "SELECT current_user='tor_app' AND NOT pg_is_in_recovery() AND inet_server_port()=15436") == t ]]
mkdir -m 700 "$work/paid-minio"
HOME="$work/paid-minio" MINIO_ROOT_USER="$TOR_TEST_S3_ACCESS_KEY" MINIO_ROOT_PASSWORD="$TOR_TEST_S3_SECRET_KEY" \
  MINIO_BROWSER=off MINIO_UPDATE=off /opt/tor-i11-bin/minio server "$work/paid-minio" \
  --address 127.0.0.1:9000 --console-address 127.0.0.1:9001 >"$work/log/paid-minio.log" 2>&1 &
minio_pid=$!
cleanup() {
  kill "$minio_pid" 2>/dev/null || true
  wait "$minio_pid" 2>/dev/null || true
  rm -f -- "$work/s334-webcrypto.json" "$work/s334-webcrypto-v2.json"
}
trap cleanup EXIT
ready=false
for attempt in $(seq 1 40); do
  kill -0 "$minio_pid" 2>/dev/null || exit 1
  if curl --noproxy '*' -fsS --max-time 2 "$TOR_TEST_S3_ENDPOINT/minio/health/ready" >/dev/null 2>&1; then
    ready=true
    break
  fi
  sleep 0.5
done
[[ $ready == true ]]
s3() {
  curl --noproxy '*' --silent --show-error --fail --max-time 10 \
    --aws-sigv4 'aws:amz:us-east-1:s3' \
    --user "$TOR_TEST_S3_ACCESS_KEY:$TOR_TEST_S3_SECRET_KEY" "$@"
}
primary="$TOR_TEST_S3_ENDPOINT/tor-private-chapter-ci"
backup="$TOR_TEST_S3_ENDPOINT/tor-s334-backup-ci"
s3 --request PUT --output /dev/null "$primary"
s3 --request PUT --output /dev/null "$backup"
for edition in v1 v2; do
  case "$edition" in
    v1) id=f0c0e034-2026-4034-8034-000000000134 ;;
    v2) id=f0c0e034-2026-4034-8034-000000000234 ;;
  esac
  key="private/chapter-versions/$id.enc"
  digest=$(psql_paid -c "SELECT encode(sha256_ciphertext,'hex') FROM storage_objects WHERE id='$id'::uuid AND state='attached' AND kek_id='content-kek-$edition'")
  [[ $digest =~ ^[0-9a-f]{64}$ ]]
  [[ $(sha256sum "$work/s334-$edition.enc" | cut -d ' ' -f 1) == "$digest" ]]
  s3 --upload-file "$work/s334-$edition.enc" --header 'If-None-Match: *' \
    --header 'Content-Type: application/octet-stream' --output /dev/null "$backup/s334/$key"
  [[ $(curl --noproxy '*' -sS --max-time 5 -o /dev/null -w '%{http_code}' "$backup/s334/$key") == 403 ]]
done
# Missing primary objects, independent KEKs, exact V1/V2 HTTP and private GET.
if ! /opt/tor-i11-bin/paid-http-test s3_34_verify_physical_paid_v1_and_rejected_keys \
    --exact --ignored --test-threads=1 --show-output >"$work/log/physical-paid-http.log" 2>&1; then
  echo 'I11_PITR_PHYSICAL_PAID_HTTP_FAILED' >&2
  exit 1
fi
grep -Fxq 'I11_S334_PHYSICAL_PAID_HTTP_OK' "$work/log/physical-paid-http.log"
# Run both grants while their original 90-second capabilities remain valid.
for file in s334-webcrypto.json s334-webcrypto-v2.json; do
  if ! TOR_PAID_GRANT_FIXTURE_PATH="$work/$file" node /opt/tor-i11-tools/paid_grant_webcrypto_e2e.mjs \
      >"$work/log/$file.log" 2>&1; then
    echo 'I11_PITR_PHYSICAL_PAID_WEBCRYPTO_FAILED' >&2
    exit 1
  fi
  grep -Fxq 'S034 real PG + private MinIO + WebCrypto: paid V1 PASS; unauthorized and tampered DENIED' "$work/log/$file.log"
done
# Compare the complete original pre-revocation witness before any destructive control.
finance=$(psql_paid -f /opt/tor-i11-tools/i11_finance_restore_facts.sql \
  -f /opt/tor-i11-tools/i11_s334_paid_recovery_facts.sql)
[[ -n "$finance" ]]
digest=$(printf '%s' "$finance" | sha256sum | cut -d ' ' -f 1)
[[ "$digest" == "$TOR_I11_FINANCE_SHA256" ]]
if ! /opt/tor-i11-bin/paid-http-test s3_34_verify_physical_paid_revocations_after_witness \
    --exact --ignored --test-threads=1 --show-output >"$work/log/physical-paid-revoke.log" 2>&1; then
  echo 'I11_PITR_PHYSICAL_PAID_REVOCATION_FAILED' >&2
  exit 1
fi
grep -Fxq 'I11_S334_PHYSICAL_PAID_REVOCATIONS_OK' "$work/log/physical-paid-revoke.log"
if psql_paid -f /opt/tor-i11-tools/i11_s334_paid_recovery_facts.sql >"$work/log/physical-paid-revoked-witness.log" 2>&1; then
  echo 'I11_PITR_PHYSICAL_PAID_REVOKED_WITNESS_ACCEPTED' >&2
  exit 1
fi
grep -Fq 'ERROR:  S334 unexpected pre-refund revocation' "$work/log/physical-paid-revoked-witness.log"
