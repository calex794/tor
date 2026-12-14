#!/usr/bin/env bash
# Evidence only; no web server, no runtime switch, no production data.
set -euo pipefail
[[ "$GITHUB_ACTIONS" == true && "$GITHUB_EVENT_NAME" == pull_request &&
   "$GITHUB_REPOSITORY" == calex794/tor &&
   "$GITHUB_HEAD_REF" == i/tor-home-query-shapes-01 &&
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

# Make the newest 64 visible titles hidden for reader 1. This catches the
# incorrect optimization that applies LIMIT before the live Hide predicate.
app <<'SQL'
INSERT INTO rec_book_preferences(user_id,book_id,hidden,revision,expires_at)
SELECT u.id,b.id,true,1,now()+interval '1 day'
FROM users u
CROSS JOIN LATERAL (
    SELECT id FROM books
    WHERE visibility='public' AND visibility_status='active'
      AND NOT admin_hold AND NOT is_deleted AND access_level='basic'
    ORDER BY created_at DESC,id DESC LIMIT 64
) b
WHERE u.email_normalized='home-load-reader-1@example.invalid'
ON CONFLICT DO NOTHING;
SQL
admin -c 'ANALYZE rec_book_preferences; ANALYZE rec_preference_accounts; ANALYZE book_recommendation_audiences;'
python3 "$dir/query_shapes.py" "$out" "$HOME_LOAD_BOOKS"
git diff --exit-code
