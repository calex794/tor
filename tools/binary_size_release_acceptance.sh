#!/usr/bin/env bash
# Release-profile acceptance, hosted CI and disposable fixtures only.
set -Eeuo pipefail
lane="${1:-}"
case "$lane" in
  paid|free|import|symbols) ;;
  *) exit 2 ;;
esac
[[ "${GITHUB_ACTIONS:-}" == true && "${RUNNER_ENVIRONMENT:-}" == github-hosted &&
   "${RUNNER_OS:-}" == Linux && "$EUID" != 0 &&
   "${PGHOST:-}" == 127.0.0.1 && "${PGPORT:-}" == 5432 &&
   "${PGUSER:-}" == postgres && "${PGDATABASE:-}" == postgres &&
   "${PGPASSWORD:-}" == tor-ci-postgres &&
   "${TEST_DATABASE_URL:-}" == postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci &&
   "${MIGRATOR_URL:-}" == postgresql://tor_migrator:tor-ci-migrate@127.0.0.1:5432/tor_ci &&
   "${TOR_TEST_S3_ENDPOINT:-}" == http://127.0.0.1:9000 &&
   "${TOR_TEST_S3_ACCESS_KEY:-}" == tor-chapter-ci-user &&
   "${TOR_TEST_S3_SECRET_KEY:-}" == tor-chapter-ci-secret-only &&
   -n "${RUNNER_TEMP:-}" && -d "$RUNNER_TEMP" ]] || {
  echo 'REFUSED: release acceptance requires isolated hosted CI' >&2
  exit 2
}
python3 - <<'PY'
import tomllib
with open("Cargo.toml", "rb") as source:
    profile = tomllib.load(source).get("profile", {}).get("release", {})
assert profile == {
    "opt-level": 3, "lto": "thin", "codegen-units": 1,
    "strip": "symbols", "panic": "unwind",
}, "unexpected release candidate profile"
PY
while IFS= read -r name; do unset "$name"; done < <(compgen -v | grep '^CARGO_PROFILE_RELEASE_' || true)
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER CARGO_TARGET_DIR
export TOR_BUILD_SHA="$(git rev-parse --verify HEAD)"
[[ "$TOR_BUILD_SHA" =~ ^[0-9a-f]{40}$ ]]
git diff --exit-code HEAD -- Cargo.lock Cargo.toml
features='s3-covers,s3-free,s3-paid,s3-chapter-import'
expected='TOR_RELEASE_CAPABILITIES s3-covers=true s3-free=true s3-paid=true s3-chapter-import=true'
evidence="$RUNNER_TEMP/tor-size-release-evidence"
mkdir -p "$evidence"
work="$(mktemp -d "$RUNNER_TEMP/tor-size-release-private.XXXXXXXX")"
trap 'rm -rf -- "$work"' EXIT
export TOR_PAID_GRANT_FIXTURE_PATH="$work/paid-grant-e2e.json"
witness() {
  local bin="$1"
  [[ "$(env -i PATH="$PATH" timeout 10s "$bin" --release-capabilities)" == "$expected" ]]
  [[ "$(env -i PATH="$PATH" timeout 10s "$bin" --release-sha)" == "$TOR_BUILD_SHA" ]]
}
release_test() {
  cargo test --release --locked -p tor-web --features "$features" "$@"
}
if [[ "$lane" == symbols ]]; then
  # One link, then split. Never match a separately compiled debug binary.
  CARGO_PROFILE_RELEASE_STRIP=none CARGO_PROFILE_RELEASE_DEBUG=line-tables-only \
    bash tools/build_tor_production_web.sh
  cp target/release/tor-web "$work/tor-web"
  objcopy --only-keep-debug "$work/tor-web" "$work/tor-web.debug"
  strip --strip-all "$work/tor-web"
  objcopy --add-gnu-debuglink="$work/tor-web.debug" "$work/tor-web"
  witness "$work/tor-web"
  build_id() { readelf -n "$1" | awk '/Build ID:/{print $3}'; }
  id="$(build_id target/release/tor-web)"
  [[ "$id" =~ ^[0-9a-f]+$ ]]
  [[ "$(build_id "$work/tor-web")" == "$id" ]]
  [[ "$(build_id "$work/tor-web.debug")" == "$id" ]]
  readelf -SW "$work/tor-web.debug" > "$work/debug.sections"
  readelf -SW "$work/tor-web" > "$work/runtime.sections"
  grep -Fq '.debug_line ' "$work/debug.sections"
  grep -Fq '.gnu_debuglink ' "$work/runtime.sections"
  ! grep -Fq '.symtab ' "$work/runtime.sections"
  objcopy --dump-section ".gnu_debuglink=$work/debuglink.bin" "$work/tor-web"
  python3 - "$work" <<'PY'
import pathlib
import sys
import zlib
root = pathlib.Path(sys.argv[1])
link = (root / "debuglink.bin").read_bytes()
name = link.split(b"\0", 1)[0]
assert name == b"tor-web.debug"
offset = (len(name) + 1 + 3) & ~3
assert len(link) == offset + 4
crc = 0
with (root / "tor-web.debug").open("rb") as source:
    for block in iter(lambda: source.read(1024 * 1024), b""):
        crc = zlib.crc32(block, crc)
assert int.from_bytes(link[offset:], "little") == crc
PY
  {
    printf 'build_id=%s\n' "$id"
    printf 'linked_bytes=%s\n' "$(stat -c%s target/release/tor-web)"
    printf 'runtime_bytes=%s\n' "$(stat -c%s "$work/tor-web")"
    printf 'debug_bytes=%s\n' "$(stat -c%s "$work/tor-web.debug")"
    printf 'runtime_sha256=%s\n' "$(sha256sum "$work/tor-web" | cut -d ' ' -f1)"
    printf 'debug_sha256=%s\n' "$(sha256sum "$work/tor-web.debug" | cut -d ' ' -f1)"
    printf 'TOR_RELEASE_DEBUGLINK_OK\n'
  } | tee "$evidence/symbols.txt"
else
  # Existing test processes use CARGO_BIN_EXE_tor-web; in-process HTTP
  # tests exercise optimized libraries. Dev features may unify at link time,
  # so this is not byte-identical production-bundle certification.
  case "$lane" in
    paid)
      export TOR_PAID_CHECKOUT_ENABLED=1 TOR_LAYER_READER_ENABLED=1 TOR_CI_PAID_E2E_PROFILE=full
      export TOR_PAID_READER_SHOTS="$work/paid-reader-shots"
      mkdir -p "$TOR_PAID_READER_SHOTS"
      release_test --test paid_grants_s3_pg -- --ignored --test-threads=1 --show-output | tee "$work/runtime.log"
      grep -Fxq 'DROP_U_TARIFF_SCHEDULED_PROCESS_RESTART_OK' "$work/runtime.log"
      grep -Fxq 'DROP_U_TARIFF_NATURAL_CRASH_RECOVERY_PROOF_OK' "$work/runtime.log"
      grep -Fxq 'CI_S034_PRIMARY_REFUND_DENIAL_OK' "$work/runtime.log"
      test -s "$TOR_PAID_GRANT_FIXTURE_PATH"
      node tools/layer_reader_minio_chromium_e2e.cjs
      node tools/paid_grant_webcrypto_e2e.mjs
      ;;
    free)
      export TOR_FREE_S3_PUBLIC_ORIGIN=http://127.0.0.1:9000
      export TOR_S3_ADMIN_MASTER_KEY=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=
      release_test --test free_author_s3_pg s349_author_form_bodyless_pg_direct_browser_and_tamper_denial \
        -- --exact --ignored --test-threads=1 --show-output | tee "$work/runtime.log"
      grep -Fq 'test s349_author_form_bodyless_pg_direct_browser_and_tamper_denial ... ok' "$work/runtime.log"
      grep -Fq '1 passed; 0 failed' "$work/runtime.log"
      ;;
    import)
      psql -X -v ON_ERROR_STOP=1 -c 'ALTER DATABASE tor_ci RENAME TO tor_test'
      export TEST_DATABASE_URL=postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_test
      # FND00 intentionally compiles only without s3-paid; retain its actual
      # process/Chromium witness, then test the worker with all release features.
      cargo test --release --locked -p tor-web --features s3-covers,s3-free,s3-chapter-import \
        --test drop_04d_worker_pg_minio candidate_profile::fnd00_free_candidate_runtime_uses_bodyless_s023 \
        -- --exact --ignored --test-threads=1 --show-output | tee "$work/free-candidate.log"
      grep -Fxq 'FND00_FREE_CANDIDATE_RUNTIME_OK' "$work/free-candidate.log"
      grep -Fq '1 passed; 0 failed' "$work/free-candidate.log"
      release_test --test drop_04d_worker_pg_minio drop_04d_real_worker_recovers_staged_pack_after_lease_expiry \
        -- --exact --ignored --test-threads=1 --show-output | tee "$work/runtime.log"
      grep -Fxq 'DROP04D_WORKER_RETRY_PASS: reclaimed stage, exact PACK, no SINGLE, atomic job' "$work/runtime.log"
      grep -Fq '1 passed; 0 failed' "$work/runtime.log"
      ;;
  esac
  witness target/release/tor-web
  {
    printf 'mode=release-test\n'
    printf 'runtime_bytes=%s\n' "$(stat -c%s target/release/tor-web)"
    printf 'runtime_sha256=%s\n' "$(sha256sum target/release/tor-web | cut -d ' ' -f1)"
    printf 'TOR_RELEASE_RUNTIME_LANE_OK %s\n' "$lane"
  } | tee "$evidence/runtime.txt"
fi
git diff --exit-code HEAD -- Cargo.lock Cargo.toml
printf 'sha=%s\nlane=%s\n%s\n' "$TOR_BUILD_SHA" "$lane" "$expected" | tee "$evidence/identity.txt"
