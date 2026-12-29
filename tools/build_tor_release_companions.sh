#!/usr/bin/env bash
# Build the other production executables and exercise these exact files in CI.
# Never connect to a real database or start the production Trace Store.
set -euo pipefail
[[ "${GITHUB_ACTIONS:-}" == true && "${RUNNER_ENVIRONMENT:-}" == github-hosted &&
   "${MIGRATOR_URL:-}" == 'postgresql://tor_migrator:tor-obs09-migrator@127.0.0.1:5432/tor_ci' &&
   "${TEST_DATABASE_URL:-}" == 'postgresql://tor_app:tor-obs09-app@127.0.0.1:5432/tor_ci' &&
   -d "${RUNNER_TEMP:-}" ]] || { echo 'TOR_RELEASE_COMPANIONS_REFUSED' >&2; exit 2; }
# The web executable has already passed the actual S3 startup smoke.
web_hash=$(sha256sum target/release/tor-web)
cargo build --release --locked -p tor-migrations --bin tor-migrate
cargo build --release --locked -p tor-observability --bin tor-trace-store
cargo build --release --locked -p tor-security --bin tor-security
[[ "$(sha256sum target/release/tor-web)" == "$web_hash" ]]
# The exact release migrator independently verifies the complete SQLx history
# in the already migrated disposable fixture; no production DB is reachable.
env -i PATH="$PATH" DATABASE_URL="$MIGRATOR_URL" \
  timeout 60s target/release/tor-migrate
work=$(mktemp -d "$RUNNER_TEMP/tor-release-trace.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
chmod 700 "$work"
env -i PATH="$PATH" timeout 10s target/release/tor-trace-store report "$work/trace.db" 1 |
  grep -E '^retained=0 matches=0 shown=0 expired=0 capacity_evicted=0$'
# Exercise the exact fourth executable offline with a single synthetic event.
cat > "$work/edge.log" <<'EVENT'
{"ts":"2026-12-20T11:59:30Z","class":"scanner_candidate","route":"other","method":"GET","allowed":"0","status":"404","limit":"-","rt":"0.001","urt":"-","upstream_status":"-","bytes":"42"}
EVENT
env -i PATH="$PATH" timeout 10s target/release/tor-security edge \
  --file "$work/edge.log" --at 2026-12-20T12:00:00Z --minutes 15 --json |
  python3 -I -c '
import json, sys
report = json.load(sys.stdin)
if (report["schema"], report["requests"], report["invalid_lines"],
        report["forwarded_denials"]) != ("tor.edge_report.v2", 1, 0, 0):
    raise SystemExit("TOR_RELEASE_SECURITY_SMOKE_FAILED")
print("TOR_RELEASE_SECURITY_SMOKE_OK")'
echo 'TOR_RELEASE_COMPANIONS_OK'
