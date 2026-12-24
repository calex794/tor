#!/usr/bin/env bash
# Only the explicit paid-reader scale witness needs its own service cgroup.
# The transient unit runs the existing fresh cluster as the unprivileged runner.
set -euo pipefail
[[ "${GITHUB_ACTIONS:-}" == true && "${RUNNER_ENVIRONMENT:-}" == github-hosted &&
   "${RUNNER_OS:-}" == Linux && "${TOR_CI_NATIVE_PG_ACCOUNTING:-}" == 1 &&
   "${PGHOST:-}" == 127.0.0.1 && "${PGPORT:-}" == 5432 &&
   "${PGUSER:-}" == postgres && "${PGDATABASE:-}" == postgres &&
   "${PGPASSWORD:-}" == tor-ci-postgres && "${RUNNER_TEMP:-}" =~ ^/[a-zA-Z0-9_./-]+$ &&
   -d "$RUNNER_TEMP" && "$(id -u)" != 0 ]] || exit 2
. /etc/os-release
[[ "$ID" == ubuntu && "$VERSION_ID" == 26.04 ]] || exit 2
root="$RUNNER_TEMP/tor-ci-pg18-native"
data="$root/data"
unit=tor-ci-pg18.service
bin=/usr/lib/postgresql/18/bin
case "${1:-}" in
  start)
    [[ -d "$data" && ! -L "$data" && -O "$data" && -f "$data/PG_VERSION" ]]
    [[ "$(cat "$data/PG_VERSION")" == 18 ]]
    [[ "$(systemctl show -p LoadState --value "$unit" 2>/dev/null || true)" == not-found ]]
    touch "$root/accounting-owned"
    sudo systemd-run --unit="$unit" --uid="$(id -u)" --gid="$(id -g)" \
      --property=Type=exec --property=Restart=no --property=CPUAccounting=yes \
      --property=MemoryAccounting=yes --property=KillSignal=SIGINT \
      --property=KillMode=mixed --property=TimeoutStopSec=30s \
      --property="StandardOutput=append:$root/server.log" \
      --property="StandardError=append:$root/server.log" \
      "$bin/postgres" -D "$data" -h 127.0.0.1 -p 5432 -k "$root/socket"
    for attempt in $(seq 1 30); do
      if "$bin/pg_isready" -h 127.0.0.1 -p 5432 -t 1 >/dev/null 2>&1; then break; fi
      sleep 1
    done
    "$bin/pg_isready" -h 127.0.0.1 -p 5432 -t 1
    pid="$(head -n 1 "$data/postmaster.pid")"
    [[ "$pid" =~ ^[0-9]+$ && "$pid" -gt 1 ]]
    [[ "$(systemctl show -p MainPID --value "$unit")" == "$pid" ]]
    grep -Fxq '0::/system.slice/tor-ci-pg18.service' "/proc/$pid/cgroup"
    test -r /sys/fs/cgroup/system.slice/tor-ci-pg18.service/cpu.stat
    test -r /sys/fs/cgroup/system.slice/tor-ci-pg18.service/memory.current
    echo 'TOR_CI_NATIVE_PG_ACCOUNTING_READY'
    ;;
  stop)
    if [[ -f "$root/accounting-owned" ]]; then
      sudo systemctl stop "$unit"
      rm -f "$root/accounting-owned"
    fi
    ;;
  *) exit 2 ;;
esac
