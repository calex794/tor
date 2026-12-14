//! Evidence only. Reuse #1873's actual PostgreSQL journal and live authority.
//! Compare the compact two-pass and fused source implementations against an
//! independent full read in the same RR transaction. No production Cache change.
use super::{Book, MAX_CANDIDATES, RankedIndex, SourceEntry, WholeIndex, baseline, fields, median, min_tier};
use super::packed::PackedEntry;
use super::super::super::super::super::{
    Authority, HYDRATE, choose, limits, snapshot::{Generation, Token}, verify,
};
use crate::domain::editorial::{EditorialError, Viewer as LiveViewer};
use sqlx::{PgPool, Postgres, Row, Transaction, postgres::{PgPoolOptions, PgRow}};
use std::{cmp::Reverse, collections::{BTreeMap, HashSet}, sync::Arc, time::{Duration, Instant}};

type Candidate = WholeIndex<PackedEntry>;

const DSN: &str = "postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci";
const MAX_SOURCE: usize = 1_001_000;
const EXISTING_BYTES: usize = 64 * 1024 * 1024;
type SourceRow = (i64, i64, i32, bool, Option<i64>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    Delta,
    Gap,
    Barrier,
    TooMany,
    TimeEdge,
}

struct Indexed {
    token: Token,
    index: Candidate,
    previous: Candidate,
}

fn decode(row: SourceRow) -> Result<Book, EditorialError> {
    // Same numeric projection as snapshot::load, including ineligible rows.
    let (id, created, tier, public, campaign) = row;
    if id <= 0 || created < 0 || !(0..=3).contains(&tier)
        || campaign.is_some_and(|id| id <= 0) {
        return Err(EditorialError::Unavailable);
    }
    Ok(Book {
        id: id as u64,
        created: created as u64,
        campaign: campaign.unwrap_or(0) as u64,
        tier: tier as u8,
        audience: 0,
        public,
        pending_deletion: false,
    })
}

async fn read_tx(pool: &PgPool) -> Transaction<'_, Postgres> {
    let mut tx = pool.begin().await.unwrap();
    limits(&mut tx, true).await.unwrap();
    // Oracle can read 1M rows or the full original SQL, outside measured
    // request traffic. This is not a change to any real request budget.
    sqlx::query("SET LOCAL statement_timeout='30s'")
        .execute(&mut *tx).await.unwrap();
    tx
}

async fn try_token(tx: &mut Transaction<'_, Postgres>) -> Result<Token, EditorialError> {
    let (r, lo, hi): (i64, i64, i64) =
        sqlx::query_as(include_str!("../../../../token.sql"))
            .fetch_one(&mut **tx).await?;
    if r <= 0 || lo >= hi {
        return Err(EditorialError::Unavailable);
    }
    Ok(Token(r, lo, hi))
}

async fn token(tx: &mut Transaction<'_, Postgres>) -> Token {
    try_token(tx).await.unwrap()
}

async fn try_full(tx: &mut Transaction<'_, Postgres>) -> Result<Vec<Book>, EditorialError> {
    let rows: Vec<SourceRow> = sqlx::query_as(include_str!("../../../../snapshot.sql"))
        .fetch_all(&mut **tx).await?;
    if rows.len() > MAX_SOURCE {
        return Err(EditorialError::Unavailable);
    }
    let books = rows.into_iter().map(decode).collect::<Result<Vec<_>, _>>()?;
    if !books.windows(2).all(|p| p[0].id < p[1].id) {
        return Err(EditorialError::Unavailable);
    }
    Ok(books)
}

async fn full(tx: &mut Transaction<'_, Postgres>) -> Vec<Book> {
    try_full(tx).await.unwrap()
}

async fn initial(pool: &PgPool) -> Indexed {
    let mut tx = read_tx(pool).await;
    let stamp = token(&mut tx).await;
    let books = full(&mut tx).await;
    tx.commit().await.unwrap();
    let index = Candidate::build(&books);
    assert!(index.bytes(&mut HashSet::new()) <= EXISTING_BYTES);
    Indexed { token: stamp, previous: index.clone(), index }
}

async fn try_plan(tx: &mut Transaction<'_, Postgres>, old: Token, now: Token)
    -> Result<(Route, Vec<i64>), EditorialError> {
    if !old.permits(old.0, now.1) {
        return Ok((Route::TimeEdge, Vec::new()));
    }
    let floor: i64 = sqlx::query_scalar(
        "SELECT floor_revision FROM public.home_rank_ci_retention WHERE singleton")
        .fetch_one(&mut **tx).await?;
    if floor <= 0 || floor > now.0 {
        return Err(EditorialError::Unavailable);
    }
    if old.0 < floor || old.0 > now.0 {
        return Ok((Route::Gap, Vec::new()));
    }
    let (seen, barrier): (i64, bool) = sqlx::query_as(
        "SELECT count(DISTINCT revision),coalesce(bool_or(book_id=0),false)
         FROM public.home_rank_ci_delta WHERE revision>$1 AND revision<=$2")
        .bind(old.0).bind(now.0).fetch_one(&mut **tx).await?;
    if seen != now.0 - old.0 {
        return Ok((Route::Gap, Vec::new()));
    }
    if barrier {
        return Ok((Route::Barrier, Vec::new()));
    }
    let keys: Vec<i64> = sqlx::query_scalar(
        "SELECT DISTINCT book_id FROM public.home_rank_ci_delta
         WHERE revision>$1 AND revision<=$2 AND book_id>0
         ORDER BY book_id LIMIT 1025")
        .bind(old.0).bind(now.0).fetch_all(&mut **tx).await?;
    if keys.len() > 1024 {
        return Ok((Route::TooMany, Vec::new()));
    }
    if !keys.windows(2).all(|p| p[0] < p[1]) {
        return Err(EditorialError::Unavailable);
    }
    Ok((Route::Delta, keys))
}

async fn plan(tx: &mut Transaction<'_, Postgres>, old: Token, now: Token)
    -> (Route, Vec<i64>) {
    try_plan(tx, old, now).await.unwrap()
}

// Missing changed rows mean delete, never leave stale keys in the index.
async fn try_changed(tx: &mut Transaction<'_, Postgres>, keys: &[i64])
    -> Result<Vec<(u64, Option<Book>)>, EditorialError> {
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    if keys.len() > 1024 || !keys.iter().all(|&id| id > 0)
        || !keys.windows(2).all(|p| p[0] < p[1]) {
        return Err(EditorialError::Unavailable);
    }
    let rows: Vec<SourceRow> = sqlx::query_as(include_str!("journal_delta.sql"))
        .bind(keys).fetch_all(&mut **tx).await?;
    if rows.len() > keys.len() {
        return Err(EditorialError::Unavailable);
    }
    let mut result = BTreeMap::new();
    for row in rows {
        let b = decode(row)?;
        if keys.binary_search(&(b.id as i64)).is_err()
            || result.insert(b.id, b).is_some() {
            return Err(EditorialError::Unavailable);
        }
    }
    Ok(keys.iter().map(|&id| (id as u64, result.remove(&(id as u64)))).collect())
}

async fn changed(tx: &mut Transaction<'_, Postgres>, keys: &[i64])
    -> Vec<(u64, Option<Book>)> {
    try_changed(tx, keys).await.unwrap()
}

fn check_source(books: &[Book], index: &Candidate) {
    assert_eq!(index.logical_bytes(), index.bytes(&mut HashSet::new()));
    assert_eq!(books.len(), index.source.len());
    index.source.check(&books.iter().copied().map(PackedEntry::from_book).collect::<Vec<_>>());
    for (i, &b) in books.iter().enumerate() {
        assert_eq!(fields(b), fields(index.source.at(i).book()), "source row {}", b.id);
    }
    let public: Vec<_> = books.iter().filter(|b| b.public).map(|b| b.id).collect();
    index.public.check(&public);
    for level in 0..3 {
        let mut recent = Vec::new();
        let mut walk = Vec::new();
        let mut campaigns = Vec::new();
        for &b in books.iter().filter(|b| min_tier(**b) == Some(level)) {
            if b.campaign == 0 {
                recent.push(Reverse((b.created, b.id)));
                walk.push(b.id);
            } else {
                campaigns.push((b.campaign, b.id));
            }
        }
        recent.sort_unstable();
        campaigns.sort_unstable();
        index.tiers[level].recent.check(&recent);
        index.tiers[level].walk.check(&walk);
        index.tiers[level].campaigns.check(&campaigns);
    }
}

fn normalized_hidden(hidden: &[i64]) -> Vec<u64> {
    assert!(hidden.len() <= 4096);
    let mut ids: Vec<_> = hidden.iter().filter_map(|&id| u64::try_from(id).ok()).collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn ordered(index: &Candidate, dense: &Generation, level: i32, bucket: i64, hidden: &[i64]) {
    assert!((0..=2).contains(&level) && bucket >= 0);
    let ids = normalized_hidden(hidden);
    assert_eq!(
        index.select(level as usize, bucket as u64, &ids, true, false),
        baseline(&dense.books, &dense.index, level as usize, bucket as u64, &ids, true, false),
        "ordered selection mismatch, level={level} bucket={bucket}"
    );
}

fn selected(index: &Candidate, level: i32, bucket: i64, hidden: &[i64])
    -> BTreeMap<i64, Option<i64>> {
    assert!((0..=2).contains(&level) && bucket >= 0);
    let ids = normalized_hidden(hidden);
    let (a, b) = index.select(level as usize, bucket as u64, &ids, true, false);
    let mut result = BTreeMap::new();
    for id in a.into_iter().chain(b) {
        let book = index.source.get(PackedEntry::key(id)).unwrap().book();
        assert!(result.insert(id as i64, (book.campaign != 0)
                              .then_some(book.campaign as i64)).is_none());
    }
    result
}

type Hydrated = (i64,String,Option<i64>,Option<i64>,Option<i64>,Option<i16>,Option<i64>,bool,i64,i64);

fn row_fields(rows: &[PgRow]) -> Vec<Hydrated> {
    let mut values: Vec<Hydrated> = rows.iter().map(|r| (
        r.get("book_id"), r.get("title"), r.get("owner_user_id"), r.get("campaign_id"),
        r.get("revision"), r.get("priority"), r.get("daily_view_target"),
        r.get("pacing_eligible"), r.get("bucket"), r.get("now_epoch"),
    )).collect();
    values.sort_unstable_by_key(|r| r.0);
    values
}

// One actual live authority query, exact dense selector as oracle, unchanged
// hydration and verify. No fallback is allowed to hide an index mismatch.
async fn live(tx: &mut Transaction<'_, Postgres>, index: &Indexed,
              dense: &Generation, viewer: Option<&LiveViewer>, compare_sql: bool) -> (usize, bool) {
    let user = viewer.map(|v| v.user_id);
    let digest = viewer.map(|v| v.session_digest.as_slice());
    let (rev, stamp, valid, level, bucket, hidden): Authority =
        sqlx::query_as(include_str!("../../../../authority.sql")).bind(user).bind(digest)
            .fetch_one(&mut **tx).await.unwrap();
    assert!(index.token.permits(rev, stamp));
    let ids = if valid {
        ordered(&index.index, dense, level, bucket, &hidden);
        ordered(&index.previous, dense, level, bucket, &hidden);
        let ids = selected(&index.index, level, bucket, &hidden);
        assert_eq!(ids, selected(&index.previous, level, bucket, &hidden));
        assert_eq!(ids, choose(dense, level, bucket, &hidden).unwrap());
        ids
    } else {
        BTreeMap::new()
    };
    let rows = if ids.is_empty() {
        Vec::new()
    } else {
        let keys: Vec<_> = ids.keys().copied().collect();
        let rows = sqlx::query(HYDRATE).bind(user).bind(digest).bind(&keys)
            .fetch_all(&mut **tx).await.unwrap();
        verify(&rows, ids).unwrap();
        rows
    };
    if compare_sql {
        let original = super::super::super::super::super::super::PgEditorial::sql_home_rows_in(tx, viewer)
            .await.unwrap();
        assert_eq!(row_fields(&rows), row_fields(&original), "exact live SQL parity");
    }
    assert!(rows.len() <= MAX_CANDIDATES);
    (rows.len(), valid)
}

async fn refresh(pool: &PgPool, old: &Arc<Indexed>, label: &str, expected: Route,
                 expected_keys: usize, readers: &[Option<&LiveViewer>], compare_sql: bool)
    -> Arc<Indexed> {
    let mut tx = read_tx(pool).await;
    let started = Instant::now();
    let now = token(&mut tx).await;
    let token_us = started.elapsed().as_micros();
    let started = Instant::now();
    let (route, keys) = plan(&mut tx, old.token, now).await;
    let plan_us = started.elapsed().as_micros();
    assert_eq!(route, expected, "{label}");
    assert_eq!(keys.len(), expected_keys, "{label}");
    let old_len = old.index.source.len();
    assert_eq!(old.previous.source.len(), old_len);
    let retained = old.index.select(2, 7, &[], true, false);
    assert_eq!(old.previous.select(2, 7, &[], true, false), retained);
    let mut delta_us = 0;
    let mut delta_rows = 0;
    let mut fused_entries = 0;
    let mut fused_nodes = 0;
    let mut previous_entries = 0;
    let mut previous_nodes = 0;
    let mut fused_ns = 0;
    let mut previous_ns = 0;
    let mut rebuild_ns = 0;
    let candidates = if route == Route::Delta {
        let start = Instant::now();
        let edits = changed(&mut tx, &keys).await;
        delta_us = start.elapsed().as_micros();
        delta_rows = edits.iter().filter(|(_, b)| b.is_some()).count();
        let prior: Vec<_> = edits.iter().map(|&(id, _)| {
            let a = old.index.source.get(PackedEntry::key(id)).map(|e| fields(e.book()));
            let b = old.previous.source.get(PackedEntry::key(id)).map(|e| fields(e.book()));
            assert_eq!(a, b);
            a
        }).collect();
        let removed = prior.iter().filter(|v| v.is_some()).count();
        let next_len = old_len - removed + delta_rows;
        assert!(next_len <= MAX_SOURCE, "source cap cannot be bypassed by a delta");
        let mut times = [Vec::new(), Vec::new()];
        let mut next_fused = None;
        let mut next_previous = None;
        for repeat in 0..5 {
            for arm in 0..2 {
                let start = Instant::now();
                if (arm + repeat) % 2 == 0 {
                    let result = old.previous.updated(&edits);
                    times[0].push(start.elapsed().as_nanos());
                    if repeat == 4 { next_previous = Some(result); } else { std::hint::black_box(result); }
                } else {
                    let result = old.index.updated_mode(&edits, true);
                    times[1].push(start.elapsed().as_nanos());
                    if repeat == 4 { next_fused = Some(result); } else { std::hint::black_box(result); }
                }
            }
        }
        previous_ns = median(&mut times[0]);
        fused_ns = median(&mut times[1]);
        let (previous, pw) = next_previous.unwrap();
        let (index, fw) = next_fused.unwrap();
        fused_entries = fw.entries;
        fused_nodes = fw.nodes;
        previous_entries = pw.entries;
        previous_nodes = pw.nodes;
        assert_eq!(index.source.len(), next_len);
        assert_eq!(previous.source.len(), next_len);
        for (i, &(id, expected)) in edits.iter().enumerate() {
            assert_eq!(old.index.source.get(PackedEntry::key(id)).map(|e| fields(e.book())), prior[i]);
            assert_eq!(old.previous.source.get(PackedEntry::key(id)).map(|e| fields(e.book())), prior[i]);
            assert_eq!(index.source.get(PackedEntry::key(id)).map(|e| fields(e.book())), expected.map(fields));
            assert_eq!(previous.source.get(PackedEntry::key(id)).map(|e| fields(e.book())), expected.map(fields));
        }
        if edits.is_empty() || edits.iter().zip(&prior).all(|((_, b), old)| b.map(fields) == *old) {
            assert_eq!(fw.nodes, 0);
            assert_eq!(fw.entries, 0);
        }
        Some((index, previous))
    } else {
        None
    };
    // Independent full numeric oracle in precisely the same RR snapshot.
    let start = Instant::now();
    let books = full(&mut tx).await;
    let full_us = start.elapsed().as_micros();
    let (index, previous) = candidates.unwrap_or_else(|| {
        let start = Instant::now();
        let index = Candidate::build(&books);
        rebuild_ns = start.elapsed().as_nanos();
        (index.clone(), index)
    });
    check_source(&books, &index);
    check_source(&books, &previous);
    assert_eq!(old.index.source.len(), old_len);
    assert_eq!(old.previous.source.len(), old_len);
    assert_eq!(old.index.select(2, 7, &[], true, false), retained);
    assert_eq!(old.previous.select(2, 7, &[], true, false), retained);
    let dense = Generation { token: now, index: RankedIndex::build(&books), books };
    for level in 0..3 {
        for bucket in [0, 7, i64::MAX] {
            for hidden in [vec![], vec![4051,4052,99961,1_000_100_000]] {
                ordered(&index, &dense, level, bucket, &hidden);
                ordered(&previous, &dense, level, bucket, &hidden);
                let expected = choose(&dense, level, bucket, &hidden).unwrap();
                assert_eq!(selected(&index, level, bucket, &hidden), expected);
                assert_eq!(selected(&previous, level, bucket, &hidden), expected);
            }
        }
    }
    let next = Arc::new(Indexed { token: now, index, previous });
    for &reader in readers {
        let (rows, valid) = live(&mut tx, &next, &dense, reader, compare_sql).await;
        assert_eq!(valid, reader.is_none_or(|v| v.session_digest != [0;32]));
        if valid { assert!(rows > 0); } else { assert_eq!(rows, 0); }
    }
    // Old token must be rejected when revision or time changes. The test
    // keeps old Arcs alive, but does not publish to the production Cache.
    if old.token.0 != now.0 || route == Route::TimeEdge {
        assert!(!old.token.permits(now.0, now.1));
    }
    tx.commit().await.unwrap();
    let bytes = next.index.bytes(&mut HashSet::new());
    let previous_bytes = next.previous.bytes(&mut HashSet::new());
    let mut seen = HashSet::new();
    let pair_bytes = old.index.bytes(&mut seen) + next.index.bytes(&mut seen);
    let mut seen_previous = HashSet::new();
    let previous_pair_bytes = old.previous.bytes(&mut seen_previous) + next.previous.bytes(&mut seen_previous);
    println!("HOME_MATRAS_JOURNAL case={label} route={route:?} keys={} delta_rows={delta_rows} token_us={token_us} plan_us={plan_us} delta_sql_us={delta_us} previous_ns={previous_ns} fused_ns={fused_ns} full_sql_us={full_us} rebuild_ns={rebuild_ns} previous_entries={previous_entries} previous_nodes={previous_nodes} fused_entries={fused_entries} fused_nodes={fused_nodes} previous_bytes={previous_bytes} fused_bytes={bytes} previous_pair_bytes={previous_pair_bytes} fused_pair_bytes={pair_bytes} existing_budget_ok={} live_cases={} sql_oracle={compare_sql}",
        keys.len(), bytes <= EXISTING_BYTES && previous_bytes <= EXISTING_BYTES, readers.len());
    assert!(bytes <= EXISTING_BYTES && previous_bytes <= EXISTING_BYTES, "{label}: logical generation budget exceeded");
    next
}

async fn edit(pool: &PgPool, sql: &'static str) {
    sqlx::raw_sql(sql).execute(pool).await.unwrap();
}

// Avoid accidental clock-boundary failures in non-time-edge cases. Actual
// time validity is never widened. At a near edge use a fresh full baseline.
async fn safe_base(pool: &PgPool, old: Arc<Indexed>) -> Arc<Indexed> {
    let wall: i64 = sqlx::query_scalar(
        "SELECT floor(extract(epoch FROM clock_timestamp())*1000000)::bigint")
        .fetch_one(pool).await.unwrap();
    if old.token.2.saturating_sub(wall) < 10_000_000 {
        let wait = old.token.2.saturating_sub(wall).max(0);
        tokio::time::sleep(Duration::from_micros(wait as u64 + 100_000)).await;
        return Arc::new(initial(pool).await);
    }
    old
}

fn guard() -> usize {
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(std::env::var("GITHUB_EVENT_NAME").as_deref(), Ok("pull_request"));
    assert_eq!(std::env::var("GITHUB_REPOSITORY").as_deref(), Ok("calex794/tor"));
    assert_eq!(std::env::var("GITHUB_HEAD_REF").as_deref(), Ok("i/tor-home-matras-journal-01"));
    assert_eq!(std::env::var("TEST_DATABASE_URL").as_deref(), Ok(DSN));
    let n = std::env::var("HOME_LOAD_BOOKS").unwrap().parse().unwrap();
    assert!([100_000, 1_000_000].contains(&n));
    n
}

#[tokio::test]
#[ignore = "only exact disposable journal/index CI fixture"]
async fn actual_journal_to_index_and_live_access() {
    let n = guard();
    let pool = PgPoolOptions::new().max_connections(1).connect(DSN).await.unwrap();
    let role: String = sqlx::query_scalar("SELECT current_database()||'|'||current_user")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(role, "tor_ci|tor_app");
    let (id, digest): (i64, Vec<u8>) = sqlx::query_as(
        "SELECT u.id,s.token_hash FROM users u JOIN sessions s ON s.user_id=u.id
         WHERE u.email_normalized='home-load-reader-1@example.invalid'")
        .fetch_one(&pool).await.unwrap();
    let reader = LiveViewer { user_id: id, session_digest: digest.try_into().unwrap() };
    let invalid = LiveViewer { user_id: id, session_digest: [0;32] };
    let readers = [None, Some(&reader), Some(&invalid)];
    let mut current = Arc::new(initial(&pool).await);
    assert_eq!(current.index.source.len(), n);
    current = safe_base(&pool,current).await;
    current = refresh(&pool,&current,"initial",Route::Delta,0,&readers,true).await;
    let mut cases = 1;

    let mutations = [
        ("metadata", "UPDATE books SET title=title||' edited' WHERE id=4051", 0),
        ("public_order", "UPDATE books SET created_at=created_at+interval '1 second' WHERE id=100", 1),
        ("hold_campaign", "UPDATE books SET admin_hold=true WHERE id=4051", 1),
        ("unhold_campaign", "UPDATE books SET admin_hold=false WHERE id=4051", 1),
        ("tier", "UPDATE books SET access_level='adult' WHERE id=302", 1),
        ("audience", "INSERT INTO book_recommendation_audiences(book_id,audience) VALUES(303,'adult')", 1),
        ("batch_64", "UPDATE books SET created_at=created_at+interval '1 second' WHERE id BETWEEN 4001 AND 4064", 64),
        ("batch_512", "UPDATE books SET created_at=created_at+interval '1 second' WHERE id BETWEEN 4051 AND 4562", 512),
        ("batch_1024", "UPDATE books SET created_at=created_at+interval '1 second' WHERE id BETWEEN 7001 AND 8024", 1024),
        ("rollback", "BEGIN; UPDATE books SET admin_hold=true WHERE id=304; ROLLBACK", 0),
    ];
    for (label, sql, keys) in mutations {
        current = safe_base(&pool,current).await;
        edit(&pool,sql).await;
        current = refresh(&pool,&current,label,Route::Delta,keys,&readers,false).await;
        cases += 1;
    }
    // Real live grants change selection without changing the source epoch.
    current = safe_base(&pool,current).await;
    sqlx::query("UPDATE users SET adult_enabled=true WHERE id=$1")
        .bind(id).execute(&pool).await.unwrap();
    current = refresh(&pool,&current,"adult_grant",Route::Delta,0,&readers,false).await;
    cases += 1;
    sqlx::query("INSERT INTO user_level_grants(user_id,level,source,source_ref_id)
                 VALUES($1,'pro_adult','moderation',NULL)")
        .bind(id).execute(&pool).await.unwrap();
    current = safe_base(&pool,current).await;
    current = refresh(&pool,&current,"pro_grant",Route::Delta,0,&readers,true).await;
    cases += 1;

    // Insert and delete a new highest raw public ID.
    let new_id = n as i64 + 100;
    current = safe_base(&pool,current).await;
    sqlx::query("INSERT INTO books(id,source_identity,target_language,title,visibility,access_level)
                 VALUES($1,'ci:journal:index','ru','New upper bound','public','basic')")
        .bind(new_id).execute(&pool).await.unwrap();
    current = refresh(&pool,&current,"insert",Route::Delta,1,&readers,false).await;
    assert_eq!(current.index.source.len(),n+1);
    current = safe_base(&pool,current).await;
    sqlx::query("DELETE FROM books WHERE id=$1").bind(new_id).execute(&pool).await.unwrap();
    current = refresh(&pool,&current,"delete",Route::Delta,1,&readers,false).await;
    assert_eq!(current.index.source.len(),n);
    cases += 2;

    current = safe_base(&pool,current).await;
    edit(&pool,"BEGIN; UPDATE books SET created_at=created_at+interval '1 second'
        WHERE id BETWEEN 22001 AND 22512;
        UPDATE books SET created_at=created_at+interval '1 second'
        WHERE id BETWEEN 22513 AND 23025; COMMIT;").await;
    current = refresh(&pool,&current,"aggregate_overflow",Route::TooMany,0,&readers,false).await;
    cases += 1;
    current = safe_base(&pool,current).await;
    edit(&pool,"UPDATE books SET created_at=created_at+interval '1 second'
                WHERE id BETWEEN 24001 AND 25025").await;
    current = refresh(&pool,&current,"barrier",Route::Barrier,0,&readers,false).await;
    cases += 1;
    current = safe_base(&pool,current).await;
    edit(&pool,"DO $$ BEGIN FOR i IN 1..65 LOOP UPDATE books SET
         created_at=created_at+interval '1 second' WHERE id=305; END LOOP; END $$;").await;
    current = refresh(&pool,&current,"evicted_base",Route::Gap,0,&readers,false).await;
    cases += 1;
    current = safe_base(&pool,current).await;
    edit(&pool,"UPDATE books SET created_at=created_at+interval '1 second' WHERE id=306").await;
    current = refresh(&pool,&current,"recovered",Route::Delta,1,&readers,false).await;
    cases += 1;

    // Actual campaign expiration without an intervening write. Its time
    // boundary must invalidate the old generation even at the same epoch.
    let mut writer = pool.begin().await.unwrap();
    sqlx::query("SELECT set_config('tor.editorial_session',repeat('a7',32),true)")
        .execute(&mut *writer).await.unwrap();
    let (campaign, edge): (i64,i64) = sqlx::query_as(
        "UPDATE editorial_campaigns SET ends_at=now()+interval '12 seconds',
         revision=revision+1,updated_at=now()
         WHERE id=(SELECT id FROM editorial_campaigns WHERE book_id=4051
              AND slot='home_promo_strip' AND status='active'
              ORDER BY priority DESC,id LIMIT 1)
         RETURNING id,floor(extract(epoch FROM ends_at)*1000000)::bigint")
        .fetch_one(&mut *writer).await.unwrap();
    writer.commit().await.unwrap();
    current = Arc::new(initial(&pool).await);
    assert_eq!(current.index.source.get(PackedEntry::key(4051)).unwrap().book().campaign,campaign as u64);
    assert!(current.token.1 < edge && current.token.2 <= edge);
    let wall: i64 = sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp())*1000000)::bigint")
        .fetch_one(&pool).await.unwrap();
    let wait = edge.saturating_sub(wall).max(0) as u64;
    assert!(wait <= 12_500_000);
    tokio::time::sleep(Duration::from_micros(wait + 100_000)).await;
    let previous_revision = current.token.0;
    current = refresh(&pool,&current,"campaign_time_edge",Route::TimeEdge,0,&readers,true).await;
    assert_eq!(current.token.0,previous_revision);
    assert_ne!(current.index.source.get(PackedEntry::key(4051)).unwrap().book().campaign,campaign as u64);
    cases += 1;
    println!("HOME_MATRAS_JOURNAL_PARITY_OK books={n} cases={cases} final_previous_bytes={} final_fused_bytes={} existing_budget_ok=true",
             current.previous.bytes(&mut HashSet::new()), current.index.bytes(&mut HashSet::new()));
    assert_eq!(cases,20);
    pool.close().await;
}

#[cfg(test)]
mod publication;
