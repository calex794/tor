#!/usr/bin/env bash
# CI-only disposable PostgreSQL and private loopback S3 fixtures.
set -euo pipefail
if [[ "${GITHUB_ACTIONS:-}" != true || "${PGHOST:-}" != 127.0.0.1 ||
      "${PGDATABASE:-}" != postgres ||
      "${TEST_DATABASE_URL:-}" != postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci ||
      "${MIGRATOR_URL:-}" != postgresql://tor_migrator:tor-ci-migrate@127.0.0.1:5432/tor_ci ]]; then
  echo 'Refusing non-isolated paid E2E fixture' >&2
  exit 2
fi
if [[ "${TOR_TEST_S3_ENDPOINT:-}" != http://127.0.0.1:9000 ]]; then
  echo 'Refusing non-loopback paid E2E S3 endpoint' >&2
  exit 2
fi
set -euo pipefail
lane="${TOR_PAID_E2E_LANE:-}"
case "$lane" in
  paid|free|import) ;;
  *) echo 'Unknown or missing paid E2E lane' >&2; exit 2 ;;
esac
# The supervisor removes its read-only token before re-entering this script.
if [[ "$lane" == paid && -n "${TOR_CI_SMART_ABORT_TOKEN:-}" ]]; then
  exec python3 tools/ci_smart_abort.py bash "$0"
fi
if [[ "$lane" == paid && ( "${TOR_CI_DROP_U_READER_LOAD:-}" == 1 ||
      "-${GITHUB_HEAD_REF:-}-" == *-drop-u-scale-reader-* ||
      "${GITHUB_HEAD_REF:-}" == test/drop-u-release-consolidated-* ) ]]; then
  export TOR_CI_DROP_U_READER_LOAD=1
else
  unset TOR_CI_DROP_U_READER_LOAD
fi
# Full is the fail-closed default. The shared selector may request quick only
# on an ordinary PR. Never shorten manual, main or explicit full acceptance.
TOR_CI_PAID_E2E_PROFILE="$(python3 tools/paid_e2e_profile.py resolve)"
export TOR_CI_PAID_E2E_PROFILE
echo "CI_PAID_E2E_PROFILE profile=$TOR_CI_PAID_E2E_PROFILE lane=$lane"
export TOR_PAID_GRANT_FIXTURE_PATH="$RUNNER_TEMP/paid-grant-e2e.json"
foundation_log="$(mktemp "$RUNNER_TEMP/tor-fnd07.XXXXXXXX")"
snapshot_log="$(mktemp "$RUNNER_TEMP/tor-s3-snapshot.XXXXXXXX")"
reader_pid=""
ready_dir=""
cleanup() {
  if [[ -n "$reader_pid" ]]; then
    kill "$reader_pid" 2>/dev/null || true
    wait "$reader_pid" 2>/dev/null || true
  fi
  rm -f "$TOR_PAID_GRANT_FIXTURE_PATH" "$foundation_log" "$snapshot_log"
  if [[ -n "$ready_dir" ]]; then
    rm -f "$ready_dir/ready"
    rmdir "$ready_dir"
  fi
}
trap cleanup EXIT
python3 tools/check_feature_layout.py
cargo fmt -p tor-web -- --check
node --check tools/paid_grant_webcrypto_e2e.mjs
node --check tools/layer_reader_minio_chromium_e2e.cjs
node --check tools/paid_reader_minio_chromium_e2e.cjs
node --check tools/s035_contiguous_paid_browser.cjs
node --check tools/paid_reader_private_media_browser.cjs
node --check tools/drop_06b_pack_chromium.cjs
node --check tools/d05_layer_toc_chromium.cjs
node --check tools/d05_layer_free_live_chromium.cjs
node --check tools/d05_four_live_layer_chromium.cjs
node --check tools/d05_four_archived_layer_live_chromium.cjs
node --check tools/drop_u_encrypted_free_browser.cjs
if [[ "$lane" == paid ]]; then
  node tools/drop_06b_pack_chromium.cjs
  # True Chromium validates 2 archived FREE + 2 Layer PAID TOC
  # without public /reader links, escaped titles, or full PACK URLs.
  node tools/d05_layer_toc_chromium.cjs
  TOR_ENOT_AUDIT_SHOTS="${TOR_PAID_READER_SHOTS:-}" cargo test -p tor-web --features s3-paid --test g09_operator_http_pg -- --ignored --test-threads=1
  TOR_PAID_CHECKOUT_ENABLED=1 TOR_LAYER_READER_ENABLED=1 cargo test -p tor-web --features s3-paid --test paid_grants_s3_pg --features s3-free -- --ignored --test-threads=1 --show-output | tee "$snapshot_log"
  # A green Cargo exit alone cannot stand in for the actual new browser cases.
  for marker in DROP_U_CHROMIUM_CURRENT_GUEST_AND_CONFIRMED_PIN_OK DROP_U_CHROMIUM_SAVED_AFTER_PAID_OK \
    DROP_U_SERVER_VERIFIED_SOURCE_RESTRICTED_SESSION_NO_GUEST_FULL_TEXT_OK \
    DROP_U_RESTRICTED_EXISTING_SOURCE_HTTP_SAME_ORIGIN_OK \
    DROP_U_ENCRYPTED_SEO_EXACT_SSR_AND_LIVE_MAP_OK \
    DROP_U_ENCRYPTED_SEO_REFRESH_WITHOUT_VISITOR_OK S060_ENCRYPTED_REBUILD_OK \
    DROP_U_ENCRYPTED_GUEST_PREFIX_LEASE_AND_BOUNDED_HTTP_OK \
    DROP_U_FREE_ASSET_EXACT_CURRENT_SAVED_CIPHERTEXT_OK \
    DROP_U_FREE_ASSET_VERIFIED_SERVER_SOURCE_OK \
    DROP_U_FREE_ASSET_SAME_ORIGIN_HTTP_OK \
    DROP_U_FREE_ASSET_CHROMIUM_OPEN_OK DROP_U_FREE_ASSET_CHROMIUM_RESTRICTED_OK \
    DROP_U_FREE_ASSET_CHROMIUM_SAVED_OK DROP_U_ENCRYPTED_PACK_CATALOG_OK \
    PACK_DIRECT_BROWSER_SYNTHETIC_OK PACK_DIRECT_BROWSER_CATALOG_OK \
    DROP_U_ENCRYPTED_PACK_SELECTION_OK DROP_U_ENCRYPTED_PACK_VERIFIED_SOURCE_OK \
    DROP_U_TARIFF_CANDIDATE_OK DROP_U_TARIFF_RECEIPT_OK DROP_U_MANUAL_TARIFF_CAS_OK \
    DROP_U_VERIFIED_TARIFF_COMMAND_OK DROP_U_TARIFF_SINGLE_PACK_RACES_OK \
    DROP_U_TARIFF_ILLUSTRATED_DENIAL_OK DROP_U_TARIFF_CHECKOUT_BOTH_ORDERS_OK \
    DROP_U_TARIFF_ILLUSTRATED_PREFLIGHT_OK DROP_U_TARIFF_ILLUSTRATED_ATOMIC_OK \
    DROP_U_TARIFF_PURCHASED_SINGLE_PACK_OK DROP_U_TARIFF_PURCHASED_ILLUSTRATED_OK \
    DROP_U_TARIFF_GUEST_PREFIX_SINGLE_PACK_OK DROP_U_TARIFF_SEO_SELECTION_OK \
    DROP_U_TARIFF_SAVED_SINGLE_PACK_OK DROP_U_TARIFF_SAVED_ILLUSTRATED_BROWSER_OK \
    DROP_U_TARIFF_PURCHASED_TEXT_BROWSER_OK DROP_U_TARIFF_PURCHASED_IMAGE_BROWSER_OK \
    DROP_U_TARIFF_SUPERSEDED_PURCHASE_OK DROP_U_TARIFF_FINANCIAL_REFUND_OK \
    DROP_U_TARIFF_REFUND_SINGLE_PACK_OK DROP_U_TARIFF_LAYER_SINGLE_PACK_OK \
    DROP_U_TARIFF_SCHEDULED_ATOMIC_OK DROP_U_TARIFF_SCHEDULED_PACK_OK \
    DROP_U_TARIFF_SCHEDULED_TWO_CHAPTER_PACK_OK DROP_U_TARIFF_SCHEDULED_ILLUSTRATED_OK \
    DROP_U_TARIFF_SCHEDULED_ORDER_RECOVERY_OK DROP_U_TARIFF_SCHEDULED_MID_READ_FENCES_OK \
    DROP_U_TARIFF_SCHEDULED_AUTHOR_RACES_OK DROP_U_TARIFF_SCHEDULED_SLOT_EDGES_OK \
    DROP_U_TARIFF_SCHEDULED_ILLUSTRATED_PACK_OK \
    DROP_U_TARIFF_STRESS_SINGLE_OK DROP_U_TARIFF_STRESS_PACK_OK \
    DROP_U_TARIFF_SCHEDULED_TICK_OK DROP_U_TARIFF_SCHEDULED_CYCLE_OK DROP_U_RUNTIME_VERIFIED_READER_OK \
    DROP_U_TARIFF_SCHEDULED_PROCESS_RESTART_OK DROP_U_TARIFF_READY_BATCH_OK \
    DROP_U_PAID_SELECTED_SOURCE_HTTP_OK DROP_U_PAID_SELECTED_SOURCE_CHROMIUM_OK \
    DROP_U_PAID_ASSET_VERIFIED_HTTP_OK DROP_U_PAID_ASSET_VERIFIED_CHROMIUM_OK; do
    if ! grep -Fxq "$marker" "$snapshot_log"; then
      echo "Missing required DROP-U reader proof: $marker" >&2
      exit 1
    fi
  done
  if [[ "${TOR_CI_DROP_U_READER_LOAD:-}" == 1 || "${GITHUB_HEAD_REF:-}" == f/seo-* ]]; then
    if ! grep -Fxq S060_CONCURRENT_READERS_OK "$snapshot_log"; then
      echo 'Missing required SEO reader proof: S060_CONCURRENT_READERS_OK' >&2
      exit 1
    fi
  fi
  python3 tools/paid_e2e_profile.py verify-log "$snapshot_log"
  if [[ "${TOR_CI_DROP_U_READER_LOAD:-}" == 1 ]]; then
    for marker in DROP_U_TARIFF_READER_BASELINE_OK DROP_U_TARIFF_READER_MIXED_OK DROP_U_TARIFF_READER_DRAIN_OK DROP_U_SCHEDULE_JITTER_RUNTIME_OK; do
      if ! grep -Eq "^$marker " "$snapshot_log"; then
        echo "Missing required DROP-U reader load proof: $marker" >&2
        exit 1
      fi
    done
    for phase in baseline mixed; do
      if ! grep -Eq "^DROP_U_TARIFF_READER_RESOURCES_OK phase=$phase " "$snapshot_log"; then
        echo "Missing required DROP-U reader load proof: DROP_U_TARIFF_READER_RESOURCES_OK phase=$phase" >&2
        exit 1
      fi
    done
  fi
  node tools/layer_reader_minio_chromium_e2e.cjs
  # Keep the 30s S3 URL checks next to their fixture, never after slow Cargo tests.
  node tools/paid_grant_webcrypto_e2e.mjs
  # The reader must finish all UI assertions and release port 3098 first.
  # Only its real 30s/90s MinIO expiry checks may overlap independent author tests.
  ready_dir="$(mktemp -d "$RUNNER_TEMP/tor-paid-browser.XXXXXXXX")"
  TOR_PAID_BROWSER_READY_PATH="$ready_dir/ready" node tools/paid_reader_minio_chromium_e2e.cjs &
  reader_pid=$!
  deadline=$((SECONDS + 180))
  while [[ ! -s "$ready_dir/ready" ]]; do
    if ! kill -0 "$reader_pid" 2>/dev/null; then
      # The child can finish between the condition and kill -0.
      [[ ! -s "$ready_dir/ready" ]] || break
      reader_status=0
      wait "$reader_pid" || reader_status=$?
      reader_pid=""
      echo 'Paid reader did not complete its browser phase' >&2
      exit "$((reader_status == 0 ? 1 : reader_status))"
    fi
    if (( SECONDS >= deadline )); then
      echo 'Paid reader browser phase timed out' >&2
      exit 1
    fi
    sleep 0.1
  done
  node tools/paid_reader_private_media_browser.cjs
  cargo test -p tor-web --features s3-paid --test paid_author_pg -- --ignored --test-threads=1
  cargo test -p tor-web --features s3-paid --test paid_scheduled_author_pg -- --ignored --test-threads=1
  # A late expiry assertion failure must block the SHA receipt too.
  reader_status=0
  wait "$reader_pid" || reader_status=$?
  reader_pid=""
  if (( reader_status != 0 )); then
    exit "$reader_status"
  fi
elif [[ "$lane" == free ]]; then
  # Both features are required; neither the default nor S3-only suites
  # execute these prepared-client unit tests. Require every named result.
  cargo test -p tor-storage --features pg,s3 --lib repositories::admin_s3_profiles::selection::free_snapshot | tee "$snapshot_log"
  for name in old_request_keeps_exact_credentials_after_new_snapshot_is_prepared \
    refuses_non_private_bucket_and_initial_review_revision \
    every_pack_capability_rejects_another_valid_bucket_before_io \
    all_pack_capabilities_pin_the_same_snapshot_until_they_are_dropped \
    slot_rejects_wrong_bucket_stale_and_nonmonotonic_identity \
    slot_concurrent_writers_only_one_cas_wins \
    slot_rotation_rollback_preserves_old_request_and_rejects_aba \
    slot_poison_fails_closed_without_recovery_or_fallback; do
    if ! grep -Fq "::${name} ... ok" "$snapshot_log"; then
      echo "Missing required prepared snapshot test: $name" >&2
      exit 1
    fi
  done
  # free_author_s3_pg includes the DROP-04b/06b PG18+MinIO cases;
  # do not rerun the same fixed-identity fixtures in this database.
  TOR_ENOT_AUDIT_SHOTS="${TOR_PAID_READER_SHOTS:-}" TOR_S3_ADMIN_MASTER_KEY=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA= TOR_FREE_S3_PUBLIC_ORIGIN=http://127.0.0.1:9000 cargo test -p tor-web --features s3-free --test free_author_s3_pg -- --ignored --test-threads=1 --show-output | tee "$snapshot_log"
  for marker in S3_ADMIN_FREE_SNAPSHOT_PG_OK S3_ADMIN_DURABLE_FREE_AUTHORIZATION_PG_OK \
    S3_ADMIN_STOPPED_FREE_RECONCILIATION_PG_OK S3_ADMIN_STOPPED_FREE_PROCESS_RESTART_PG_OK; do
    if ! grep -Fxq "$marker" "$snapshot_log"; then
      echo "Missing $marker" >&2
      exit 1
    fi
  done
  # D-05/#1022: a real old Layer buyer opens immutable FREE V1
  # from private SINGLE after owner deletion and moderator approval.
  TOR_FREE_S3_PUBLIC_ORIGIN=http://127.0.0.1:9000 cargo test -p tor-web --features s3-free,s3-paid --test layer_free_private_s3_pg -- --ignored --test-threads=1 --show-output | tee "$snapshot_log"
  for marker in DROP_U_LAYER_ARCHIVE_SELECTED_SOURCE_OK DROP_U_LAYER_ARCHIVE_ASSET_HTTP_OK \
    DROP_U_LAYER_ARCHIVE_ASSET_CHROMIUM_OK DROP_U_LAYER_ARCHIVE_ASSET_INFLIGHT_REVOKE_OK; do
    if ! grep -Fxq "$marker" "$snapshot_log"; then
      echo "Missing $marker" >&2
      exit 1
    fi
  done
  # DROP-07a: actual-byte evidence only, on this disposable PG/MinIO.
  # These checks cannot authorize orphan classification or S3 DELETE.
  cargo test -p tor-books --test free_expected_inventory_pg -- --ignored --test-threads=1 --show-output
  cargo test -p tor-books --test free_inventory_cycles_pg -- --ignored --test-threads=1 --show-output
  cargo test -p tor-storage --features s3 --test free_expected_inventory_s3 -- --ignored --test-threads=1 --show-output
else
  # IMPORT owns all six original FND07 proof markers. Its operator fixture is independent.
  cargo test -p tor-web --features s3-free --test free_inventory_operator_pg_minio -- --ignored --test-threads=1 --show-output | tee "$foundation_log"
  bash tools/drop_04d_worker_ci.sh | tee -a "$foundation_log"
  python3 tools/verify_ci_gate.py record-foundation paid-private-e2e "$foundation_log"
fi
if [[ "$lane" == paid ]]; then
  python3 tools/verify_ci_gate.py record-paid-lane "$lane" "$snapshot_log"
else
  python3 tools/verify_ci_gate.py record-paid-lane "$lane"
fi
