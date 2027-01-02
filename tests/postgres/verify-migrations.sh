#!/usr/bin/env bash
# PostgreSQL 18 integration smoke, used only with disposable CI test DBs.
set -Eeuo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."

# Match SQLx's exact leading marker. Ordinary contiguous files retain their
# existing shared transaction; each marked file gets its own psql invocation.
# Explicit failure propagation also applies when this function is tested in if.
apply() {
  local db=$1; shift
  local migration first_line
  local args=()
  for migration in "$@"; do
    first_line=$(head -n 1 -- "$migration") || return
    if [[ $first_line == '-- no-transaction'* ]]; then
      if (( ${#args[@]} )); then
        psql -X -v ON_ERROR_STOP=1 -1 -d "$db" "${args[@]}" || return
        args=()
      fi
      psql -X -v ON_ERROR_STOP=1 -d "$db" -f "$migration" || return
    else
      args+=(-f "$migration")
    fi
  done
  if (( ${#args[@]} )); then
    psql -X -v ON_ERROR_STOP=1 -1 -d "$db" "${args[@]}" || return
  fi
}

main() {
  python3 tools/check_migration_sources.py
  : "${PGHOST:?}"
  : "${PGUSER:?}"
  : "${PGPASSWORD:?}"

  psql -X -v ON_ERROR_STOP=1 -d postgres -c 'CREATE DATABASE tor_migrations_fresh'
  psql -X -v ON_ERROR_STOP=1 -d postgres -c 'CREATE DATABASE tor_migrations_upgrade'

  local migrations
  mapfile -t migrations < <(find migrations -maxdepth 1 -name '*.sql' -printf '%p\n' | LC_ALL=C sort)
  if (( ${#migrations[@]} < 10 )); then
    echo 'Expected nine pinned SQL migrations and additive TOR migrations' >&2
    exit 1
  fi

  # Fresh installation.
  apply tor_migrations_fresh "${migrations[@]}"
  PGDATABASE=tor_migrations_fresh python3 tests/postgres/quality_guardian_smoke.py
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_fresh -f tests/postgres/migrations-smoke.sql
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_fresh -f tests/postgres/panda-inbox.sql
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_fresh -f tests/postgres/panda-delivery.sql
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_fresh -f tests/postgres/panda-admin-test-delivery.sql
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_fresh -f tests/postgres/panda-identity.sql
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_fresh -f tests/postgres/panda-admin-test-link.sql
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_fresh -f tests/postgres/panda-admin-test-consent.sql

  # Data installed before the remaining additive migrations must survive.
  apply tor_migrations_upgrade "${migrations[@]:0:6}"
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_upgrade <<'SQL'
INSERT INTO books(source_identity,target_language,title,visibility)
  VALUES ('ci-preexisting', 'ru', 'Existing book', 'public');
SQL
  # FND-01: retain two S3-only FREE editions and a saved historical V1
  # across actual subsequent DROP and SQLx schema migrations.
  local split_index=-1 i
  for (( i=6; i<${#migrations[@]}; i++ )); do
    if [[ ${migrations[i]##*/} == \
         202811163749_drop_free_placement_generations.sql ]]; then
      split_index=$i
      break
    fi
  done
  if (( split_index <= 6 )); then
    echo 'FND-01 upgrade boundary not found in SQLx tree' >&2
    exit 1
  fi
  apply tor_migrations_upgrade "${migrations[@]:6:$((split_index-6))}"
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_upgrade \
    -f tests/postgres/fnd01-seed-retained-s3.sql
  # The final additive FND-00 migration enables paid bodyless versions.
  # First preserve an actual historical PG-backed PAID V1 purchase and V2
  # publication in the installed prior schema; then apply the new guards.
  local paid_index=-1
  for (( i=split_index; i<${#migrations[@]}; i++ )); do
    if [[ ${migrations[i]##*/} == \
         202998431705_paid_bodyless_verified_edition.sql ]]; then
      paid_index=$i
      break
    fi
  done
  if (( paid_index <= split_index )); then
    echo 'FND-01 paid bodyless upgrade boundary not found in SQLx tree' >&2
    exit 1
  fi
  apply tor_migrations_upgrade "${migrations[@]:split_index:$((paid_index-split_index))}"
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_upgrade \
    -f tests/postgres/fnd01-seed-paid-legacy.sql
  # AUTH-PROFILE-03a: seed legacy public mailbox names immediately before
  # installing the privacy constraint, not into a fresh already-guarded schema.
  local privacy_index=-1
  for (( i=paid_index; i<${#migrations[@]}; i++ )); do
    if [[ ${migrations[i]##*/} == \
         202999100072_auth_public_name_email_privacy.sql ]]; then
      privacy_index=$i
      break
    fi
  done
  if (( privacy_index <= paid_index )); then
    echo 'AUTH-PROFILE-03a upgrade boundary not found' >&2
    exit 1
  fi
  apply tor_migrations_upgrade "${migrations[@]:paid_index:$((privacy_index-paid_index))}"
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_upgrade \
    -f tests/postgres/auth-profile-03a-seed.sql
  # R3: seed real historical first-release facts before installing the
  # ordered projection, rather than only testing an empty upgrade.
  local release_index=-1
  for (( i=privacy_index; i<${#migrations[@]}; i++ )); do
    if [[ ${migrations[i]##*/} == \
         202999211808_home_release_ordered_facts.sql ]]; then
      release_index=$i
      break
    fi
  done
  if (( release_index <= privacy_index )); then
    echo 'R3 ordered-release upgrade boundary not found' >&2
    exit 1
  fi
  apply tor_migrations_upgrade "${migrations[@]:privacy_index:$((release_index-privacy_index))}"
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_upgrade \
    -f tests/postgres/home-release-r3-seed.sql
  python3 tests/postgres/home_release_r3_cost.py
  apply tor_migrations_upgrade "${migrations[@]:release_index}"
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_upgrade \
    -f tests/postgres/home-release-r3-verify.sql
  python3 tests/postgres/home_release_r3_concurrency.py
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_upgrade \
    -f tests/postgres/auth-profile-03a-verify.sql
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_fresh \
    -f tests/postgres/auth-profile-03a-guard.sql
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_upgrade \
    -f tests/postgres/fnd01-verify-retained-s3.sql
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_upgrade \
    -f tests/postgres/fnd01-verify-paid-legacy.sql
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_upgrade -Atqc \
    "SELECT count(*) FROM books WHERE source_identity='ci-preexisting'" | grep -qx '1'
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_upgrade -f tests/postgres/migrations-smoke.sql
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_upgrade -f tests/postgres/panda-inbox.sql
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_upgrade -f tests/postgres/panda-delivery.sql
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_upgrade -f tests/postgres/panda-admin-test-delivery.sql
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_upgrade -f tests/postgres/panda-identity.sql
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_upgrade -f tests/postgres/panda-admin-test-link.sql
  psql -X -v ON_ERROR_STOP=1 -d tor_migrations_upgrade -f tests/postgres/panda-admin-test-consent.sql

  bash tests/postgres/verify-migration-modes.sh
  echo 'PG18: fresh SQL migrations PASS, retained FREE S3-only V1/V2 + purchased PAID V1/V2 upgrade PASS, privacy/constraints PASS'
}

if [[ ${BASH_SOURCE[0]} == "$0" ]]; then
  main "$@"
fi
