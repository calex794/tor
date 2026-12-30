#!/usr/bin/env bash
# DROP-04d: a fresh queue for the real worker; do not consume older fixtures.
set -Eeuo pipefail
if [[ ${GITHUB_ACTIONS:-} != true || ${PGHOST:-} != 127.0.0.1 ||
      ${PGUSER:-} != postgres || ${PGDATABASE:-} != postgres ||
      ${TEST_DATABASE_URL:-} != postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci ||
      ${MIGRATOR_URL:-} != postgresql://tor_migrator:tor-ci-migrate@127.0.0.1:5432/tor_ci ||
      ${TOR_TEST_S3_ENDPOINT:-} != http://127.0.0.1:9000 ]]; then
  echo 'REFUSE: DROP worker requires disposable CI PostgreSQL and MinIO' >&2
  exit 2
fi
# Same authority as the receipt verifier; no caller-provided load override.
load_chapters=$(python3 tools/verify_ci_gate.py import-load-chapters)
psql -X -v ON_ERROR_STOP=1 -c 'CREATE DATABASE tor_test OWNER tor_migrator'
psql -X -v ON_ERROR_STOP=1 -d tor_test <<'SQL'
REVOKE ALL ON DATABASE tor_test FROM PUBLIC;
GRANT CONNECT ON DATABASE tor_test TO tor_app;
REVOKE CREATE ON SCHEMA public FROM PUBLIC;
GRANT USAGE ON SCHEMA public TO tor_app;
ALTER DEFAULT PRIVILEGES FOR ROLE tor_migrator IN SCHEMA public
  GRANT SELECT,INSERT,UPDATE,DELETE ON TABLES TO tor_app;
ALTER DEFAULT PRIVILEGES FOR ROLE tor_migrator IN SCHEMA public
  GRANT USAGE,SELECT ON SEQUENCES TO tor_app;
SQL
DATABASE_URL="${MIGRATOR_URL%/tor_ci}/tor_test" cargo run -p tor-migrations --bin tor-migrate
export TEST_DATABASE_URL="${TEST_DATABASE_URL%/tor_ci}/tor_test"
# Keep the DROP runtime smoke on the exact FREE candidate feature set (no paid).
features=s3-free,s3-chapter-import,s3-covers
cargo test -p tor-books --test free_import_transport_pg -- --ignored --test-threads=1 --show-output
cargo test -p tor-web --features "$features" --test drop_04d_worker_pg_minio -- --ignored --test-threads=1 --show-output --skip drop_04d_100k_bounded_worker_import --skip auth_read_restricted_matrix
cargo test -p tor-web --features "$features" --test drop_04e_worker_faults -- --ignored --test-threads=1 --show-output
TOR_DROP_LOAD_CHAPTERS="$load_chapters" cargo test -p tor-web --features "$features" --test drop_04d_worker_pg_minio drop_04d_100k_bounded_worker_import -- --ignored --test-threads=1 --show-output

# AUTH-READ: the ordinary import suite is finished and its database is
# disposable. Retire it, then create a genuinely fresh database under
# the existing migrator-approved name. No production allowlist change.
# Rename only after migrations succeed; the isolated Rust matrix verifies
# and replaces the closed fence only after creating the approved book.
# Cleanup tracks the database we just created.
psql -X -v ON_ERROR_STOP=1 -c 'DROP DATABASE tor_test WITH (FORCE)'
psql -X -v ON_ERROR_STOP=1 -c 'CREATE DATABASE tor_test OWNER tor_migrator'
matrix_database=tor_test
trap 'psql -X -v ON_ERROR_STOP=1 -c "DROP DATABASE IF EXISTS $matrix_database WITH (FORCE)"' EXIT
psql -X -v ON_ERROR_STOP=1 -d tor_test <<'SQL'
REVOKE ALL ON DATABASE tor_test FROM PUBLIC;
GRANT CONNECT ON DATABASE tor_test TO tor_app;
REVOKE CREATE ON SCHEMA public FROM PUBLIC;
GRANT USAGE ON SCHEMA public TO tor_app;
ALTER DEFAULT PRIVILEGES FOR ROLE tor_migrator IN SCHEMA public
  GRANT SELECT,INSERT,UPDATE,DELETE ON TABLES TO tor_app;
ALTER DEFAULT PRIVILEGES FOR ROLE tor_migrator IN SCHEMA public
  GRANT USAGE,SELECT ON SEQUENCES TO tor_app;
SQL
DATABASE_URL="${MIGRATOR_URL%/tor_ci}/tor_test" cargo run -p tor-migrations --bin tor-migrate
psql -X -v ON_ERROR_STOP=1 -c 'ALTER DATABASE tor_test RENAME TO tor_auth_read_ci'
matrix_database=tor_auth_read_ci
matrix_log="$(mktemp)"
trap 'rm -f "$matrix_log"; psql -X -v ON_ERROR_STOP=1 -c "DROP DATABASE IF EXISTS $matrix_database WITH (FORCE)"' EXIT
env TEST_DATABASE_URL="${TEST_DATABASE_URL%/tor_test}/tor_auth_read_ci" \
    TOR_AUTH_READ_MATRIX_CI=1 TOR_SEO_MODE=public TOR_SEO_HTTP_READY=1 \
    TOR_CHAPTER_SEO_HTTP_READY=1 TOR_CHAPTER_SEO_RENDER_GENERATION=1 \
    TOR_PUBLIC_ORIGIN=https://pandaolate.ru TOR_FREE_S3_PUBLIC_ORIGIN=http://127.0.0.1:9000 \
    TOR_FREE_PACK_READER_ENABLED=1 \
    cargo test -p tor-web --features "$features" --test drop_04d_worker_pg_minio \
        seo_restricted_matrix::auth_read_restricted_matrix -- --exact --ignored --test-threads=1 --show-output | tee "$matrix_log"
for marker in 'AUTH_READ_OWNER_PILOT_PASS: owner CAS, scope, CSRF, audit, open restore' \
              'AUTH_READ_DB_SCOPE_PASS: exact validated scope, direct SQL denial, closed restore' \
              'AUTH_READ_GENERAL_SCOPE_PASS: exact general scope, runtime admission, audited restore' \
              'AUTH_READ_GENERAL_INDEPENDENT_SEO_PASS: real binary, owner CAS, guest denial, authenticated full source, missing prerequisite refusal'; do
  if ! grep -Fxq "$marker" "$matrix_log"; then
    echo "Missing AUTH-READ matrix proof: $marker" >&2
    exit 1
  fi
done
