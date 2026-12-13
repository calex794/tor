#!/usr/bin/env bash
# Existing k6 HTTP workflow only; never use the public site or a live database.
set -euo pipefail
[[ "$GITHUB_ACTIONS" == true && "$GITHUB_EVENT_NAME" == pull_request &&
   "$GITHUB_REPOSITORY" == calex794/tor && "$GITHUB_HEAD_REF" == i/tor-home-mixed-load-01 &&
   "$PGHOST" == 127.0.0.1 && "${PGPORT:-5432}" == 5432 &&
   "$PGDATABASE" == postgres && "$PGUSER" == postgres &&
   "$PGPASSWORD" == tor-load-ci-superuser &&
   "$TEST_DATABASE_URL" == postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci &&
   "$MIGRATOR_URL" == postgresql://tor_migrator:tor-load-ci-migrate@127.0.0.1:5432/tor_ci ]] ||
  { echo 'Refusing non-isolated home load test' >&2; exit 1; }
[[ "$(psql -X -qAt -v ON_ERROR_STOP=1 "$TEST_DATABASE_URL" \
  -c 'SELECT current_database(),current_user')" == 'tor_ci|tor_app' ]] || exit 1

out="$RUNNER_TEMP/tor-load/home-mixed"
mkdir -p "$out"
git rev-parse HEAD > "$out/commit.txt"
nproc > "$out/cpu-count.txt"
free -h > "$out/memory.txt"
k6 version > "$out/k6-version.txt"
psql -X -qAt -v ON_ERROR_STOP=1 "$TEST_DATABASE_URL" \
  -f tests/load/home_mixed_seed.sql 2>&1 | tee "$out/seed.txt"
psql -X -qAt -v ON_ERROR_STOP=1 "$MIGRATOR_URL" -c \
  'ANALYZE editorial_campaigns; ANALYZE users; ANALYZE sessions; ANALYZE rec_preference_accounts; ANALYZE rec_book_preferences; ANALYZE books; ANALYZE chapters; ANALYZE chapter_versions; ANALYZE chapter_publications; ANALYZE chapter_first_release_events; ANALYZE home_release_facts;'
psql -X -qAt -v ON_ERROR_STOP=1 "$TEST_DATABASE_URL" -c \
  "SELECT count(*) FROM books; SELECT count(*) FROM editorial_campaigns WHERE slot='home_promo_strip' AND status='active'; SELECT count(DISTINCT book_id) FROM editorial_campaigns WHERE slot='home_promo_strip' AND status='active';" \
  > "$out/fixture-counts.txt"
psql -X -qAt -v ON_ERROR_STOP=1 "$TEST_DATABASE_URL" \
  -f tests/load/home_mixed_oracle.sql > "$out/oracle.json"
psql -X -qAt -v ON_ERROR_STOP=1 "$TEST_DATABASE_URL" \
  -f tests/load/home_mixed_releases.sql > "$out/releases.json"
export HOME_MIXED_ORACLE="$out/oracle.json"
export HOME_RELEASE_ORACLE="$out/releases.json"
# Retain exact source/projection parity and physical table/index size.
# Seed overhead is shared by both arms, not a write-amplification A/B.
psql -X -qAt -v ON_ERROR_STOP=1 "$TEST_DATABASE_URL" -c "
 SELECT count(*) FROM (
   (SELECT e.chapter_id,c.book_id,e.created_at FROM chapter_first_release_events e
    JOIN chapters c ON c.id=e.chapter_id
    EXCEPT SELECT chapter_id,book_id,released_at FROM home_release_facts)
   UNION ALL
   (SELECT chapter_id,book_id,released_at FROM home_release_facts
    EXCEPT SELECT e.chapter_id,c.book_id,e.created_at FROM chapter_first_release_events e
    JOIN chapters c ON c.id=e.chapter_id)
 ) delta;" > "$out/projection-parity.txt"
[[ "$(cat "$out/projection-parity.txt")" == 0 ]] || exit 1
psql -X -qAt -v ON_ERROR_STOP=1 "$TEST_DATABASE_URL" -c "
 SELECT count(*),pg_total_relation_size('public.home_release_facts'),
   pg_relation_size('public.home_release_facts_order_idx'),
   pg_relation_size('public.home_release_chapter_identity_idx')
 FROM home_release_facts;" | tee "$out/projection-size.txt"
export HOME_ORGANIC_EVIDENCE="$out/organic-sql"
if [[ "${1:-}" == rank-parity ]]; then
  export HOME_RANK_BIN="$out/home-rank-probe"
  rustc --edition=2024 -D warnings -O tests/load/home_rank_probe/main.rs -o "$HOME_RANK_BIN"
  python3 tests/load/home_rank_pg.py
  python3 tests/load/home_rank_freshness.py
  python3 tests/load/home_rank_singleflight.py
  git diff --exit-code
  exit 0
fi
candidate=m3
if [[ "${1:-}" == rank-http || "${1:-}" == rec-http || "${1:-}" == hydrate-http ]]; then
  candidate=m9b
  export HOME_RANK_BIN="$out/home-rank-probe"
  rustc --edition=2024 -D warnings -O tests/load/home_rank_probe/main.rs -o "$HOME_RANK_BIN"
  python3 tests/load/home_rank_pg.py
  psql -X -qAt -v ON_ERROR_STOP=1 "$MIGRATOR_URL" -f tests/load/home_rank_epoch.sql
else
  python3 tests/load/home_organic_parity.py
fi

baseline=m0
rec_mode=0
hydrate_mode=0
if [[ "${1:-}" == hydrate-http ]]; then
  python3 tests/load/home_rank_hydrate.py
  baseline=h0
  candidate="$(cat "$out/hydrate-winner.txt")"
  [[ "$candidate" == h0 || "$candidate" == h1 || "$candidate" == h2 ]] || exit 1
  if [[ "$candidate" == h0 ]]; then
    baseline=r3
    candidate=r5
  fi
  export HOME_REC_FEED_ORACLE="$out/rec-feed-oracle.json"
  hydrate_mode=1
elif [[ "${1:-}" == rec-http ]]; then
  python3 tests/load/home_feed_parity.py
  baseline=g0
  candidate="$(cat "$out/rec-feed-winner.txt")"
  [[ "$candidate" == g0i || "$candidate" == g1 ]] || exit 1
  export HOME_REC_FEED_ORACLE="$out/rec-feed-oracle.json"
  rec_mode=1
fi

server_pid=''
monitors=()
cleanup() {
  for pid in "${monitors[@]}"; do kill "$pid" 2>/dev/null || true; done
  if [[ -n "$server_pid" ]]; then kill "$server_pid" 2>/dev/null || true; wait "$server_pid" 2>/dev/null || true; fi
  for pid in "${monitors[@]}"; do wait "$pid" 2>/dev/null || true; done
  monitors=()
  server_pid=''
}
trap cleanup EXIT

start_server() {
  local organic_variant="$variant" feed_variant=g0 release_variant=r3 hydrate_variant=h0
  if [[ "$hydrate_mode" == 1 ]]; then
    organic_variant=m9b
    release_variant=r5
    case "$variant" in
      h0|h1|h2) hydrate_variant="$variant" ;;
      r3|r5) release_variant="$variant" ;;
      *) exit 1 ;;
    esac
  elif [[ "$rec_mode" == 1 ]]; then
    organic_variant=m9b
    feed_variant="$variant"
    if [[ "$variant" == g0 ]]; then
      psql -X -qAt -v ON_ERROR_STOP=1 "$MIGRATOR_URL" -c \
        'DROP INDEX IF EXISTS public.home_feed_probe_recent_idx; ANALYZE books;'
    else
      psql -X -qAt -v ON_ERROR_STOP=1 "$MIGRATOR_URL" -c \
        "CREATE INDEX IF NOT EXISTS home_feed_probe_recent_idx ON public.books(created_at DESC,id DESC) WHERE visibility='public' AND visibility_status='active' AND lifecycle_status<>'pending_deletion' AND NOT admin_hold AND NOT is_deleted; ANALYZE books;"
    fi
  fi
  DATABASE_URL="$TEST_DATABASE_URL" TOR_LISTEN_ADDR=127.0.0.1:3097 \
   TOR_PUBLIC_ORIGIN=http://127.0.0.1:3097 TOR_AUTH_ENABLED=1 \
   TOR_PAID_CHECKOUT_ENABLED=0 TOR_EDITORIAL_PROMOTION_ENABLED=1 \
   TOR_CI_HOME_RELEASE_VARIANT="$release_variant" TOR_CI_HOME_ORGANIC_VARIANT="$organic_variant" TOR_CI_HOME_FEED_VARIANT="$feed_variant" TOR_CI_HOME_HYDRATE_VARIANT="$hydrate_variant" TOR_CI_HOME_SQLX_TIMING=1 TOR_CI_PERF02_POOL_TIMING=1 \
   ./target/release/tor-web > "$out/server.log" 2>&1 &
  server_pid="$!"
  ready=0
  for _ in $(seq 1 60); do
    if curl -fsS --max-time 2 http://127.0.0.1:3097/readyz >/dev/null 2>&1; then ready=1; break; fi
    if ! kill -0 "$server_pid" 2>/dev/null; then break; fi
    sleep 1
  done
  [[ "$ready" == 1 ]] || { echo 'Home load server did not become ready'; exit 1; }
  pidstat -h -u -r -d -C 'tor-web|k6|postgres' 1 > "$out/pidstat.txt" 2>&1 &
  monitors+=("$!")
  vmstat 1 > "$out/vmstat.txt" 2>&1 &
  monitors+=("$!")
  (
    while kill -0 "$server_pid" 2>/dev/null; do
      printf '%s\t' "$(date -u +%FT%TZ)"
      psql -X -qAt -c "SELECT coalesce(state,'unknown')||'/'||
           coalesce(wait_event_type,'cpu-or-none')||'/'||
           coalesce(wait_event,'none')||':'||count(*)
        FROM pg_stat_activity WHERE datname='tor_ci' AND usename='tor_app'
        GROUP BY state,wait_event_type,wait_event ORDER BY 1" | tr '\n' ';'
      printf '\n'
      sleep 2
    done
  ) > "$out/pg-waits.tsv" 2>&1 &
  monitors+=("$!")
}
run_profile() {
  local mode="$1" rate="$2" result
  printf '%s\t%s\tstart\t%s\n' "$mode" "$rate" "$(date -u +%FT%T.%3NZ)" >> "$out/stages.tsv"
  if HOME_SQLX_REQUIRED=1 HOME_PHASES_REQUIRED=1 HOME_LOAD_MODE="$mode" HOME_LOAD_RATE="$rate" k6 run \
    --summary-export "$out/summary-$mode-$rate.json" tests/load/home_mixed.js \
    2>&1 | tee "$out/k6-$mode-$rate.log"; then
    result=PASS
  else
    result=FAIL
  fi
  printf '%s\t%s\tfinish\t%s\n' "$mode" "$rate" "$(date -u +%FT%T.%3NZ)" >> "$out/stages.tsv"
  printf '%s\t%s\t%s\n' "$mode" "$rate" "$result" >> "$out/results.tsv"
  [[ "$result" == PASS ]]
}

root="$out"
for round in 1 2; do
  if [[ "$round" == 1 ]]; then order=("$baseline" "$candidate"); else order=("$candidate" "$baseline"); fi
  for variant in "${order[@]}"; do
    out="$root/round-$round-$variant"
    mkdir -p "$out"
    printf 'mode\ttarget_rps\toutcome\n' > "$out/results.tsv"
    printf 'mode\ttarget_rps\tevent\tutc\n' > "$out/stages.tsv"
    start_server
    # Preserve the cold request separately; warm both arms identically.
    for warmup in 1 2; do
      curl -sS --max-time 10 -o "$out/warmup-$warmup.html" \
        -w 'status=%{http_code} total_s=%{time_total}\n' \
        http://127.0.0.1:3097/ > "$out/warmup-$warmup.txt" || true
      sleep 1
    done
    run_profile control 25 || true
    for rate in 5 25 100; do run_profile steady "$rate" || true; done
    cleanup
    if [[ "$variant" == m9b || "$rec_mode" == 1 || "$hydrate_mode" == 1 ]]; then
      grep 'HOME_RANK_RUNTIME_LOAD' "$out/server.log" | tee "$out/rank-loads.txt"
    fi
  done
done
python3 - "$root" <<'PY'
import json
import sys
from pathlib import Path
root=Path(sys.argv[1])
rows=[]
for trial in sorted(root.glob("round-*-*")):
    _,rnd,variant=trial.name.split("-")
    for line in (trial/"results.tsv").read_text().splitlines()[1:]:
        mode,rate,verdict=line.split("\t")
        row={"round":int(rnd),"variant":variant,"mode":mode,
             "target_rps":int(rate) if mode!="control" else None,
             "k6_result":verdict,"measured":False}
        path=trial/f"summary-{mode}-{rate}.json"
        if path.exists():
            metrics=json.loads(path.read_text()).get("metrics",{})
            def get(name,key):
                m=metrics.get(name,{})
                return m.get(key,m.get("values",{}).get(key))
            for name in ("home_attempts","home_complete","home_guest_requests","home_member_requests",
                         "home_guest_complete","home_member_complete","home_missing_strip",
                         "home_incomplete_strip","home_acl_or_duplicate_error",
                         "home_http_or_cache_error","home_sqlx_measured",
                         "home_sqlx_missing","home_release_oracle_error","home_rec_oracle_error","dropped_iterations"):
                row[name]=get(name,"count")
            for name in ("http_req_duration","home_sqlx_queries","home_sqlx_client_ms",
                         "home_sqlx_acquires","home_sqlx_acquire_total_ms",
                         "home_sqlx_acquire_max_ms","home_complete_ms",
                         "home_organic_count","home_editorial_count"):
                row[name]={q:get(name,q) for q in ("med","p(95)","p(99)")}
            row["home_phase_missing"]=get("home_phase_missing","count")
            row["home_phase_measured"]=get("home_phase_measured","count")
            phase_names=("latest","releases","rising","public_covers","public_render",
                         "session","mixed","mixed_covers","mixed_cdn","fallback",
                         "rec_actor","rec_feed","navigation","renewal","other")
            row["phases"]={name: {
                "calls":get("home_phase_"+name+"_calls","count"),
                **{kind:{q:get("home_phase_"+name+"_"+kind+"_ms",q)
                         for q in ("med","p(95)","p(99)")}
                   for kind in ("wall","query","acquire")}
            } for name in phase_names}
            row["http_rps"]=get("http_reqs","rate")
            row["complete_rps"]=get("home_complete","rate")
            attempts=row["home_attempts"]
            row["measured"]=isinstance(attempts,(int,float)) and attempts>0
            if row["measured"]:
                row["complete_fraction"]=row["home_complete"]/attempts
                row["complete_over_scheduled"]=row["home_complete"]/(attempts+(row["dropped_iterations"] or 0))
        rows.append(row)
(root/"mixed-home.json").write_text(json.dumps(rows,indent=2)+"\n")
for row in rows:
    print("HOME_MIXED_ORGANIC_AB",json.dumps(row),flush=True)
if len(rows)!=16 or not all(row["measured"] for row in rows):
    raise SystemExit("missing measured mixed-home stage")
if any(r["home_acl_or_duplicate_error"]!=0 or r["home_release_oracle_error"]!=0 or r["home_sqlx_missing"]!=0 or
       r["home_rec_oracle_error"]!=0 or
       r["home_phase_missing"]!=0 or r["home_phase_measured"]!=r["home_sqlx_measured"] or
       r["home_sqlx_measured"]!=r["home_attempts"]-r["home_http_or_cache_error"]
       for r in rows):
    raise SystemExit("authority, release parity or SQLx evidence missing")
# A failing M0 control remains baseline evidence. The candidate must pass.
if any(r["mode"]=="control" and r["variant"] not in ("m0","g0","h0","r3") and r["k6_result"]!="PASS" for r in rows):
    raise SystemExit("candidate mixed-home control failed")
PY
git diff --exit-code
