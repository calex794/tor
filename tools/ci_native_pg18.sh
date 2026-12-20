#!/usr/bin/env bash
# GitHub-hosted CI only: fresh non-root PostgreSQL 18 cluster, no Docker or sudo.
set -euo pipefail

if [[ "${GITHUB_ACTIONS:-}" != true || "${RUNNER_ENVIRONMENT:-}" != github-hosted ||
      "${RUNNER_OS:-}" != Linux || "${PGHOST:-}" != 127.0.0.1 ||
      "${PGPORT:-}" != 5432 || "${PGUSER:-}" != postgres ||
      "${PGDATABASE:-postgres}" != postgres ||
      ! "${RUNNER_TEMP:-}" =~ ^/[a-zA-Z0-9_./-]+$ || ! -d "${RUNNER_TEMP:-}" ]]; then
  echo 'Refusing non-disposable native PostgreSQL CI invocation' >&2
  exit 2
fi
# Only the fixed disposable CI role passwords are permitted.
case "${PGPASSWORD:-}" in
  tor-disposable-ci-only|tor-ci-postgres|isolated-ci-only|tor-reader-ci-superuser|tor-cover-browser-ci-superuser|tor-f02-ci-superuser) ;;
  *) echo 'Refusing non-disposable PostgreSQL credential' >&2; exit 2 ;;
esac
# The explicit runner label and binary major must agree; never silently test PG16.
. /etc/os-release
if [[ "$ID" != ubuntu || "$VERSION_ID" != 26.04 || "$(id -u)" == 0 ]]; then
  echo 'Native PostgreSQL requires non-root Ubuntu 26.04' >&2
  exit 2
fi

bin=/usr/lib/postgresql/18/bin
root="$RUNNER_TEMP/tor-ci-pg18-native"
data="$root/data"

case "${1:-}" in
  start)
    start_ns="$(date +%s%N)"
    umask 077
    # Fresh directory only; never take over an existing cluster or listener.
    mkdir -m 700 -- "$root"
    mkdir -m 700 -- "$root/socket"
    pwfile="$root/password"
    trap 'rm -f -- "$pwfile"' EXIT
    printf '%s\n' "$PGPASSWORD" > "$pwfile"
    for tool in initdb pg_ctl psql pg_isready; do
      test -x "$bin/$tool"
    done
    if "$bin/pg_isready" -h 127.0.0.1 -p 5432 -t 1 >/dev/null 2>&1; then
      echo 'Unexpected existing PostgreSQL listener' >&2
      exit 1
    fi
    "$bin/initdb" -D "$data" --username=postgres --pwfile="$pwfile" \
      --auth=scram-sha-256 --encoding=UTF8 --locale=en_US.UTF-8 --locale-provider=libc
    "$bin/pg_ctl" -D "$data" -l "$root/server.log" -w -t 30 start \
      -o "-h 127.0.0.1 -p 5432 -k $root/socket"
    version="$("$bin/psql" -XAt -v ON_ERROR_STOP=1 -d postgres -c 'SHOW server_version_num')"
    [[ "$version" =~ ^18[0-9]{4}$ ]]
    "$bin/psql" -XAt -v ON_ERROR_STOP=1 -d postgres \
      -c "SELECT inet_server_addr()='127.0.0.1'::inet AND current_user='postgres'" |
      grep -qx t
    psql --version | grep -E '^psql \(PostgreSQL\) 18(\.|$)'
    "$bin/psql" -X -v ON_ERROR_STOP=1 -d postgres \
      -c 'SHOW server_encoding' \
      -c 'SELECT datcollate, datctype, datlocprovider FROM pg_database WHERE datname=current_database()'
    printf 'TOR_CI_NATIVE_PG_READY major=18 version=%s startup_ms=%s docker_pulls=0\n' \
      "$version" "$(( ($(date +%s%N) - start_ns) / 1000000 ))"
    ;;
  stop)
    if [[ -f "$data/PG_VERSION" ]] && "$bin/pg_ctl" -D "$data" status >/dev/null 2>&1; then
      "$bin/pg_ctl" -D "$data" -w -t 30 stop -m fast
    fi
    ;;
  *)
    echo 'Usage: ci_native_pg18.sh start|stop' >&2
    exit 2
    ;;
esac
