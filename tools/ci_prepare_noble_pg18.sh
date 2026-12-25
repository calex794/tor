#!/usr/bin/env bash
# Native PG18 only on the two Ubuntu 24.04 GitHub-hosted compatibility lanes.
# Keep the release ABI and physical recovery host unchanged. No registry pull.
set -euo pipefail
[[ "${GITHUB_ACTIONS:-}" == true && "${RUNNER_ENVIRONMENT:-}" == github-hosted &&
   "${RUNNER_OS:-}" == Linux && "${TOR_CI_NATIVE_PG_NOBLE:-}" == 1 &&
   "${PGHOST:-}" == 127.0.0.1 && "${PGPORT:-}" == 5432 &&
   "${PGUSER:-}" == postgres && "${PGDATABASE:-}" == postgres &&
   ( "${PGPASSWORD:-}" == tor-ci-postgres || "${PGPASSWORD:-}" == tor-obs09-pg ) &&
   "${RUNNER_TEMP:-}" =~ ^/[a-zA-Z0-9_./-]+$ && -d "$RUNNER_TEMP" &&
   "$(id -u)" != 0 ]] || { echo 'Refusing non-disposable Noble PG18 setup' >&2; exit 2; }
. /etc/os-release
[[ "$ID" == ubuntu && "$VERSION_ID" == 24.04 && "$(dpkg --print-architecture)" == amd64 ]] || exit 2
bin=/usr/lib/postgresql/18/bin
if [[ -x "$bin/initdb" && -x "$bin/pg_dump" && -x "$bin/pg_restore" ]]; then
  echo 'TOR_CI_NOBLE_PG18_PREINSTALLED'
else
  # The stock runner already ships postgresql-common. Refuse an unexpected image
  # rather than permitting package installation to create a default cluster.
  test -f /etc/postgresql-common/createcluster.conf
  if command -v pg_isready >/dev/null && pg_isready -h 127.0.0.1 -p 5432 -t 1 >/dev/null 2>&1; then
    echo 'Unexpected existing PostgreSQL listener' >&2; exit 1
  fi
  bash tools/ci_prepare_ubuntu_mirror.sh
  # APT verifies repository signatures as the _apt sandbox user.
  # RUNNER_TEMP ancestors can be private even when the leaf is mode 0755.
  # Use a unique, traversable directory and verify actual key readability.
  work="$(mktemp -d /tmp/tor-ci-pgdg.XXXXXXXX)"
  trap 'rm -rf -- "$work"' EXIT
  chmod 755 "$work"
  mkdir -m 755 "$work/sources"
  curl --fail --silent --show-error --proto '=https' --tlsv1.2 --retry 3 \
    --connect-timeout 10 --max-time 40 --max-filesize 32768 \
    https://www.postgresql.org/media/keys/ACCC4CF8.asc --output "$work/pgdg.asc"
  key_info="$(gpg --batch --show-keys --with-colons "$work/pgdg.asc")"
  fingerprint="$(printf '%s\n' "$key_info" | awk -F: '$1=="pub" {primary=1; next} $1=="fpr" && primary {print $10; primary=0}')"
  [[ "$fingerprint" == B97B0AFCAA1A47F044F244A07FCC7D46ACCC4CF8 ]]
  gpg --batch --dearmor --output "$work/pgdg.gpg" "$work/pgdg.asc"
  chmod 644 "$work/pgdg.gpg"
  sudo -u _apt test -r "$work/pgdg.gpg"
  cp /etc/apt/sources.list.d/ubuntu.sources "$work/sources/ubuntu.sources"
  cat > "$work/sources/pgdg.sources" <<EOF
Types: deb
URIs: https://apt.postgresql.org/pub/repos/apt
Suites: noble-pgdg
Components: main
Architectures: amd64
Signed-By: $work/pgdg.gpg
EOF
  # Use only the stock Ubuntu sources and the explicit signed Noble PGDG suite.
  apt_options=(-o "Dir::Etc::sourcelist=/dev/null" -o "Dir::Etc::sourceparts=$work/sources"
    -o APT::Get::List-Cleanup=false -o Acquire::Retries=3)
  printf '\ncreate_main_cluster = false\n' | sudo tee -a /etc/postgresql-common/createcluster.conf >/dev/null
  sudo apt-get "${apt_options[@]}" update -qq
  sudo env DEBIAN_FRONTEND=noninteractive apt-get "${apt_options[@]}" \
    -o Dpkg::Options::=--force-confold install -y --no-install-recommends postgresql-18 postgresql-client-18
  echo 'TOR_CI_NOBLE_PG18_SIGNED_PACKAGES_OK'
fi
for tool in postgres initdb pg_ctl psql pg_isready pg_dump pg_restore; do
  test -x "$bin/$tool"
done
"$bin/postgres" --version | grep -E '^postgres \(PostgreSQL\) 18(\.|$)'
"$bin/pg_dump" --version | grep -E '^pg_dump \(PostgreSQL\) 18(\.|$)'
if "$bin/pg_isready" -h 127.0.0.1 -p 5432 -t 1 >/dev/null 2>&1; then
  echo 'Unexpected existing PostgreSQL listener after package preparation' >&2; exit 1
fi
touch "$RUNNER_TEMP/tor-ci-noble-pg18-ready"
