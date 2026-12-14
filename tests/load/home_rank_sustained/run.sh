#!/usr/bin/env bash
# Evidence only; no web server, no runtime switch, no production data.
set -euo pipefail
[[ "$GITHUB_ACTIONS" == true && "$GITHUB_EVENT_NAME" == pull_request &&
   "$GITHUB_REPOSITORY" == calex794/tor &&
   "$GITHUB_HEAD_REF" == i/tor-home-index-compact-journal-01 &&
   "$PGHOST" == 127.0.0.1 && "$PGDATABASE" == postgres && "$PGUSER" == postgres &&
   "$TEST_DATABASE_URL" == postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci &&
   "$MIGRATOR_URL" == postgresql://tor_migrator:tor-load-ci-migrate@127.0.0.1:5432/tor_ci &&
   ( "$HOME_LOAD_BOOKS" == 100000 || "$HOME_LOAD_BOOKS" == 1000000 ) ]] || exit 1
[[ "$(psql -X -qAt -v ON_ERROR_STOP=1 "$TEST_DATABASE_URL" \
  -c 'SELECT current_database(),current_user')" == 'tor_ci|tor_app' ]] || exit 1
dir=tests/load/home_rank_sustained
out="$RUNNER_TEMP/tor-home-rank-sustained"
mkdir -p "$out"
git rev-parse HEAD > "$out/commit.txt"
nproc > "$out/cpus.txt"
free -h > "$out/memory.txt"
app() { psql -X -qAt -v ON_ERROR_STOP=1 "$TEST_DATABASE_URL" "$@"; }
admin() { psql -X -qAt -v ON_ERROR_STOP=1 "$MIGRATOR_URL" "$@"; }
app <<'SQL'
INSERT INTO books(id,source_identity,target_language,title,visibility,access_level)
SELECT n,'ci:load:book:'||n,'ru','Home rank book '||n,'public','basic'
FROM generate_series(1,100000) n;
SQL
app -f "$dir/seed.sql" 2>&1 | tee "$out/seed.log"
if [[ "$HOME_LOAD_BOOKS" == 1000000 ]]; then
  # Commit in batches; avoid a 900k-row transition buffer in one statement.
  for ((start=100001; start<=1000000; start+=100000)); do
    end=$((start+99999))
    if (( end > 1000000 )); then end=1000000; fi
    app -c "INSERT INTO books(id,source_identity,target_language,title,visibility,access_level)
      SELECT n,'ci:load:book:'||n,'ru','Home rank book '||n,'public','basic'
      FROM generate_series($start,$end) n;"
  done
fi
admin -c 'ANALYZE editorial_campaigns; ANALYZE users; ANALYZE sessions;
 ANALYZE rec_preference_accounts; ANALYZE rec_book_preferences; ANALYZE books;
 ANALYZE chapters; ANALYZE chapter_versions; ANALYZE chapter_publications;
 ANALYZE chapter_first_release_events; ANALYZE home_release_facts;'
[[ "$(app -c 'SELECT count(*) FROM books')" == "$HOME_LOAD_BOOKS" ]] || exit 1


# Install only on the already seeded disposable database. Do not edit the
# installed migration or weaken E1. Companion journal shares its revision.
admin -f "$dir/delta_install.sql" > "$out/delta-install.log" 2>&1
# Actual PostgreSQL snapshot rows and journal consumed inside Rust.
# Keep the fixture mostly basic, with real adult/pro-adult and audience cases.
app -c "UPDATE books SET access_level='adult' WHERE id BETWEEN 101 AND 164;
        UPDATE books SET access_level='pro_adult' WHERE id BETWEEN 201 AND 264;
        INSERT INTO book_recommendation_audiences(book_id,audience) VALUES(301,'adult');"
# Run the three-selector differential and extended memory churn before
# the database bridge. Keep logs for each independent gate.
cargo test --release -p tor-ads --lib home_rank::ci_blocks::tiered -- \
    --ignored --nocapture --test-threads=1 2>&1 | tee "$out/compact-index.log"
cargo test --release -p tor-ads --lib home_rank::ci_blocks::journal -- \
    --ignored --nocapture --test-threads=1 2>&1 | tee "$out/journal-index.log"
git diff --exit-code
