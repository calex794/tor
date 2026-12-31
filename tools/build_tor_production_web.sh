#!/usr/bin/env bash
# One production build profile shared by release delivery and required CI.
# Compiled capabilities are not runtime permission or feature activation.
set -euo pipefail
# Stamp the immutable binary with the checked-out release SHA, not a runtime setting.
TOR_BUILD_SHA=$(git rev-parse --verify HEAD)
[[ "$TOR_BUILD_SHA" =~ ^[0-9a-f]{40}$ ]]
# Use the actual build start, rounded to the minute, not the commit or deploy time.
TOR_BUILD_STARTED_AT=$(date -u '+%Y-%m-%dT%H:%M:00Z')
export TOR_BUILD_SHA TOR_BUILD_STARTED_AT
cargo build --locked --release -p tor-web --features 's3-covers,s3-free,s3-paid,s3-chapter-import'
expected='TOR_RELEASE_CAPABILITIES s3-covers=true s3-free=true s3-paid=true s3-chapter-import=true'
actual=$(env -i PATH="$PATH" timeout 10s target/release/tor-web --release-capabilities)
[[ "$actual" == "$expected" ]] || {
  echo 'TOR_RELEASE_REFUSED: production binary lacks required compiled capabilities' >&2
  exit 1
}
printf '%s\n' "$actual"
actual_sha=$(env -i PATH="$PATH" timeout 10s target/release/tor-web --release-sha)
[[ "$actual_sha" == "$TOR_BUILD_SHA" ]] || {
  echo 'TOR_RELEASE_REFUSED: compiled release SHA differs from checkout' >&2
  exit 1
}
printf 'TOR_RELEASE_VERSION_OK %s\n' "$actual_sha"
actual_time=$(env -i PATH="$PATH" timeout 10s target/release/tor-web --release-build-time)
[[ "$actual_time" == "$TOR_BUILD_STARTED_AT" ]] || {
  echo 'TOR_RELEASE_REFUSED: compiled build time differs from build start' >&2
  exit 1
}
printf 'TOR_RELEASE_BUILD_TIME_OK %s\n' "$actual_time"
