//! Evidence only. Actual journal and live authority in a PG18 RR transaction.
//! Uses compact disjoint tiers with cached public bounds. Never publish this
//! diagnostic as the production Cache. Retain the existing 64 MiB limit.
use super::*;
use super::tiered::TieredIndex;
use super::super::{Authority, HYDRATE, choose, limits, snapshot::{Generation, Token}, verify};
use crate::domain::editorial::Viewer as LiveViewer;
use super::super::ranked::RankedIndex;
use sqlx::{PgPool, Postgres, Row, Transaction, postgres::{PgPoolOptions, PgRow}};
use std::{collections::BTreeMap, time::{Duration, Instant}};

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
    index: TieredIndex,
}

fn decode(row: SourceRow) -> Book {
    // Same numeric projection as snapshot::load, including ineligible rows.
    let (id, created, tier, public, campaign) = row;
    assert!(id > 0 && created >= 0 && (0..=3).contains(&tier));
    assert!(campaign.is_none_or(|id| id > 0));
    Book {
        id: id as u64,
        created: created as u64,
        campaign: campaign.unwrap_or(0) as u64,
        tier: tier as u8,
        audience: 0,
        public,
        pending_deletion: false,
    }
}

fn fields(b: Book) -> (u64, u64, u64, u8, u8, bool, bool) {
    (b.id, b.created, b.campaign, b.tier, b.audience, b.public, b.pending_deletion)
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

async fn token(tx: &mut Transaction<'_, Postgres>) -> Token {
    let (r, lo, hi): (i64, i64, i64) =
        sqlx::query_as(include_str!("../token.sql"))
            .fetch_one(&mut **tx).await.unwrap();
    assert!(r > 0 && lo < hi);
    Token(r, lo, hi)
}

async fn full(tx: &mut Transaction<'_, Postgres>) -> Vec<Book> {
    let rows: Vec<SourceRow> = sqlx::query_as(include_str!("../snapshot.sql"))
        .fetch_all(&mut **tx).await.unwrap();
    assert!(rows.len() <= MAX_SOURCE);
    let books: Vec<_> = rows.into_iter().map(decode).collect();
    assert!(books.windows(2).all(|p| p[0].id < p[1].id));
    books
}

async fn initial(pool: &PgPool) -> Indexed {
    let mut tx = read_tx(pool).await;
    let stamp = token(&mut tx).await;
    let books = full(&mut tx).await;
    tx.commit().await.unwrap();
    let index = TieredIndex::build(&books);
    assert!(index.bytes() <= EXISTING_BYTES, "full source exceeds existing generation budget");
    Indexed { token: stamp, index }
}

async fn plan(tx: &mut Transaction<'_, Postgres>, old: Token, now: Token)
    -> (Route, Vec<i64>) {
    if !old.permits(old.0, now.1) {
        return (Route::TimeEdge, Vec::new());
    }
    let floor: i64 = sqlx::query_scalar(
        "SELECT floor_revision FROM public.home_rank_ci_retention WHERE singleton")
        .fetch_one(&mut **tx).await.unwrap();
    assert!(floor > 0 && floor <= now.0);
    if old.0 < floor || old.0 > now.0 {
        return (Route::Gap, Vec::new());
    }
    let (seen, barrier): (i64, bool) = sqlx::query_as(
        "SELECT count(DISTINCT revision),coalesce(bool_or(book_id=0),false)
         FROM public.home_rank_ci_delta WHERE revision>$1 AND revision<=$2")
        .bind(old.0).bind(now.0).fetch_one(&mut **tx).await.unwrap();
    if seen != now.0 - old.0 {
        return (Route::Gap, Vec::new());
    }
    if barrier {
        return (Route::Barrier, Vec::new());
    }
    let keys: Vec<i64> = sqlx::query_scalar(
        "SELECT DISTINCT book_id FROM public.home_rank_ci_delta
         WHERE revision>$1 AND revision<=$2 AND book_id>0
         ORDER BY book_id LIMIT 1025")
        .bind(old.0).bind(now.0).fetch_all(&mut **tx).await.unwrap();
    if keys.len() > 1024 {
        return (Route::TooMany, Vec::new());
    }
    assert!(keys.windows(2).all(|p| p[0] < p[1]));
    (Route::Delta, keys)
}

// Missing changed rows mean delete, never leave stale keys in the index.
async fn changed(tx: &mut Transaction<'_, Postgres>, keys: &[i64])
    -> Vec<(u64, Option<Book>)> {
    if keys.is_empty() {
        return Vec::new();
    }
    assert!(keys.len() <= 1024 && keys.iter().all(|&id| id > 0));
    let rows: Vec<SourceRow> = sqlx::query_as(include_str!("journal_delta.sql"))
        .bind(keys).fetch_all(&mut **tx).await.unwrap();
    assert!(rows.len() <= keys.len());
    let mut result = BTreeMap::new();
    for row in rows {
        let b = decode(row);
        assert!(keys.binary_search(&(b.id as i64)).is_ok());
        assert!(result.insert(b.id, b).is_none());
    }
    keys.iter().map(|&id| (id as u64, result.remove(&(id as u64)))).collect()
}

fn check_source(books: &[Book], index: &TieredIndex) {
    index.check();
    assert_eq!(books.len(), index.source.len);
    for (i, &b) in books.iter().enumerate() {
        assert_eq!(fields(b), fields(index.source.at(i).0), "source row {}", b.id);
    }
}

fn selected(index: &TieredIndex, level: i32, bucket: i64, hidden: &[i64])
    -> BTreeMap<i64, Option<i64>> {
    assert!((0..=2).contains(&level) && bucket >= 0 && hidden.len() <= 4096);
    let mut ids: Vec<_> = hidden.iter().filter_map(|&id| u64::try_from(id).ok()).collect();
    ids.sort_unstable();
    ids.dedup();
    let (a, b) = index.select(level as usize, bucket as u64, &ids, true, false);
    let mut result = BTreeMap::new();
    for id in a.into_iter().chain(b) {
        let book = index.source.get(entry_key(id)).unwrap().0;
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
        sqlx::query_as(include_str!("../authority.sql")).bind(user).bind(digest)
            .fetch_one(&mut **tx).await.unwrap();
    assert!(index.token.permits(rev, stamp));
    let ids = if valid {
        let ids = selected(&index.index, level, bucket, &hidden);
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
        let original = super::super::super::PgEditorial::sql_home_rows_in(tx, viewer)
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
    let old_len = old.index.source.len;
    let retained = old.index.select(2, 7, &[], true, false);
    let mut delta_us = 0;
    let mut delta_rows = 0;
    let mut touched = 0;
    let mut directory = 0;
    let mut update_us = 0;
    let index = if route == Route::Delta {
        let start = Instant::now();
        let edits = changed(&mut tx, &keys).await;
        delta_us = start.elapsed().as_micros();
        delta_rows = edits.iter().filter(|(_, b)| b.is_some()).count();
        let removed = keys.iter().filter(|&&id|
            old.index.source.get(entry_key(id as u64)).is_some()).count();
        let next_len = old_len - removed + delta_rows;
        assert!(next_len <= MAX_SOURCE, "source cap cannot be bypassed by a delta");
        let start = Instant::now();
        let (index, work) = old.index.updated(&edits);
        update_us = start.elapsed().as_micros();
        touched = work.touched;
        directory = work.directory;
        assert_eq!(index.source.len, next_len);
        Some(index)
    } else {
        None
    };
    // Independent full numeric oracle in precisely the same RR snapshot.
    let start = Instant::now();
    let books = full(&mut tx).await;
    let full_us = start.elapsed().as_micros();
    let index = index.unwrap_or_else(|| TieredIndex::build(&books));
    check_source(&books, &index);
    assert_eq!(old.index.source.len, old_len);
    assert_eq!(old.index.select(2, 7, &[], true, false), retained);
    let dense = Generation { token: now, index: RankedIndex::build(&books), books };
    for level in 0..3 {
        for bucket in [0, 7, i64::MAX] {
            for hidden in [vec![], vec![4051,4052,99961,1_000_100_000]] {
                assert_eq!(selected(&index, level, bucket, &hidden),
                    choose(&dense, level, bucket, &hidden).unwrap());
            }
        }
    }
    let next = Arc::new(Indexed { token: now, index });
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
    let bytes = next.index.bytes();
    println!("HOME_JOURNAL_INDEX case={label} route={route:?} keys={} delta_rows={delta_rows} token_us={token_us} plan_us={plan_us} delta_sql_us={delta_us} update_us={update_us} full_sql_us={full_us} touched={touched} directory={directory} estimated_bytes={bytes} existing_budget_ok={} live_cases={} sql_oracle={compare_sql}",
        keys.len(), bytes <= EXISTING_BYTES, readers.len());
    assert!(bytes <= EXISTING_BYTES, "{label}: candidate exceeds generation budget");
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
    assert_eq!(std::env::var("GITHUB_HEAD_REF").as_deref(), Ok("i/tor-home-index-compact-journal-01"));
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
    assert_eq!(current.index.source.len, n);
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
    assert_eq!(current.index.source.len,n+1);
    current = safe_base(&pool,current).await;
    sqlx::query("DELETE FROM books WHERE id=$1").bind(new_id).execute(&pool).await.unwrap();
    current = refresh(&pool,&current,"delete",Route::Delta,1,&readers,false).await;
    assert_eq!(current.index.source.len,n);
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
    assert_eq!(current.index.source.get(entry_key(4051)).unwrap().0.campaign,campaign as u64);
    assert!(current.token.1 < edge && current.token.2 <= edge);
    let wall: i64 = sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp())*1000000)::bigint")
        .fetch_one(&pool).await.unwrap();
    let wait = edge.saturating_sub(wall).max(0) as u64;
    assert!(wait <= 12_500_000);
    tokio::time::sleep(Duration::from_micros(wait + 100_000)).await;
    let previous_revision = current.token.0;
    current = refresh(&pool,&current,"campaign_time_edge",Route::TimeEdge,0,&readers,true).await;
    assert_eq!(current.token.0,previous_revision);
    assert_ne!(current.index.source.get(entry_key(4051)).unwrap().0.campaign,campaign as u64);
    cases += 1;
    println!("HOME_JOURNAL_INDEX_PARITY_OK books={n} cases={cases} final_estimated_bytes={} existing_budget_ok={}",
             current.index.bytes(),current.index.bytes()<=EXISTING_BYTES);
    assert_eq!(cases,20);
    assert!(current.index.bytes()<=EXISTING_BYTES,"final source exceeds existing generation budget");
    pool.close().await;
}
