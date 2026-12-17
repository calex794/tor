//! Logged PostgreSQL projection experiment. Only synthetic fixture scopes.
//! No installed schema, runtime endpoint, or identity collection.
use super::*;
use sqlx::{Connection, PgConnection, Postgres, Transaction};
use std::collections::BTreeSet;
use std::io::Write;
use tor_recommendations::domain::flow_engine::reading_session::{
    ReadingFrame, SessionActivity, WINDOW_SLOTS,
};

const FIRST: u64 = 3000;
const COMPLETED: u64 = 3060;
const MAX_BATCH: usize = 256;

#[derive(Clone, Copy)]
struct Claim {
    sid: i64,
    edition: i64,
    window: i64,
    foreground: i32,
    engaged: i32,
    segments: i32,
}

// Frozen test clock and pre-authorized fixture keys. Production must bind
// these values to a server-issued grant and a transactional admission clock.
fn admit(sid: i64, edition: i64, bytes: &[u8]) -> Option<Claim> {
    if sid <= 0 || edition <= 0 {
        return None;
    }
    let frame = ReadingFrame::decode(bytes)?;
    let (window, foreground, engaged, segments) = frame.parts();
    let end = window.checked_add(WINDOW_SLOTS - 1)?;
    if end < FIRST || window > COMPLETED {
        return None;
    }
    let mut activity = SessionActivity::new(FIRST)?;
    activity.merge(frame, COMPLETED).ok()?;
    Some(Claim {
        sid,
        edition,
        window: i64::try_from(window).ok()?,
        foreground: i32::try_from(foreground).ok()?,
        engaged: i32::try_from(engaged).ok()?,
        segments: i32::from(segments),
    })
}

fn claim(sid: i64, edition: i64, window: u64, f: u32, e: u32, p: u16) -> Claim {
    let frame = ReadingFrame::new(window, f, e, p).unwrap();
    admit(sid, edition, &frame.encode()).unwrap()
}

async fn configure(conn: &mut PgConnection, schema: &str) {
    sqlx::query("SELECT set_config('search_path',$1,false)")
        .bind(schema)
        .execute(&mut *conn)
        .await
        .unwrap();
    let actual: String = sqlx::query_scalar("SELECT current_schema()::text")
        .fetch_one(&mut *conn)
        .await
        .unwrap();
    assert_eq!(actual, schema);
    for command in [
        "SET statement_timeout='5s'",
        "SET lock_timeout='3s'",
        "SET synchronous_commit=on",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(command))
            .execute(&mut *conn)
            .await
            .unwrap();
    }
}

async fn app(schema: &str) -> PgConnection {
    let url = current_analytics::url("TEST_DATABASE_URL", "tor_app");
    let mut conn = PgConnection::connect(&url).await.unwrap();
    let identity: (String, String) =
        sqlx::query_as("SELECT current_database()::text,current_user::text")
            .fetch_one(&mut conn)
            .await
            .unwrap();
    assert_eq!(identity, ("tor_ci".to_owned(), "tor_app".to_owned()));
    configure(&mut conn, schema).await;
    let create: bool = sqlx::query_scalar("SELECT has_schema_privilege($1,'CREATE')")
        .bind(schema)
        .fetch_one(&mut conn)
        .await
        .unwrap();
    assert!(!create);
    conn
}

async fn install(owner: &mut PgConnection, schema: &str) {
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&mut *owner)
        .await
        .unwrap();
    configure(owner, schema).await;
    for statement in [
        "CREATE TABLE rs_time (
           sid bigint NOT NULL CHECK(sid>0),
           window_slot bigint NOT NULL CHECK(window_slot>=0 AND window_slot%30=0),
           foreground integer NOT NULL CHECK(foreground BETWEEN 1 AND 1073741823),
           engaged integer NOT NULL CHECK(engaged>=0 AND (engaged & ~foreground)=0),
           PRIMARY KEY(sid,window_slot)
         )",
        "CREATE TABLE rs_edition (
           sid bigint NOT NULL CHECK(sid>0),
           edition bigint NOT NULL CHECK(edition>0),
           segments integer NOT NULL CHECK(segments BETWEEN 1 AND 65535),
           PRIMARY KEY(sid,edition)
         )",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut *owner)
            .await
            .unwrap();
    }
    for grant in [
        format!("GRANT USAGE ON SCHEMA {schema} TO tor_app"),
        format!("GRANT SELECT,INSERT,UPDATE ON ALL TABLES IN SCHEMA {schema} TO tor_app"),
    ] {
        sqlx::query(sqlx::AssertSqlSafe(grant))
            .execute(&mut *owner)
            .await
            .unwrap();
    }
    let logged: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace
         WHERE n.nspname=$1 AND c.relname IN ('rs_time','rs_edition')
           AND c.relpersistence='p' AND c.relkind='r'",
    )
    .bind(schema)
    .fetch_one(&mut *owner)
    .await
    .unwrap();
    assert_eq!(logged, 2);
    let fsync: String = sqlx::query_scalar("SHOW fsync")
        .fetch_one(&mut *owner)
        .await
        .unwrap();
    assert_eq!(fsync, "on");
}

// Group before row locking. OR against the latest committed row under the
// SQL upsert lock, never against a stale read. The two tables are committed
// atomically; repeating cumulative bits is idempotent. Authenticated FLOW
// admission and its separate durable receipts remain a subsequent gate.
async fn apply(
    tx: &mut Transaction<'_, Postgres>,
    claims: &[Claim],
) -> Result<(u64, u64), sqlx::Error> {
    assert!(!claims.is_empty() && claims.len() <= MAX_BATCH);
    let sid: Vec<_> = claims.iter().map(|c| c.sid).collect();
    let window: Vec<_> = claims.iter().map(|c| c.window).collect();
    let edition: Vec<_> = claims.iter().map(|c| c.edition).collect();
    let foreground: Vec<_> = claims.iter().map(|c| c.foreground).collect();
    let engaged: Vec<_> = claims.iter().map(|c| c.engaged).collect();
    let segments: Vec<_> = claims.iter().map(|c| c.segments).collect();
    let time = sqlx::query(
        "INSERT INTO rs_time(sid,window_slot,foreground,engaged)
         SELECT sid,window_slot,bit_or(foreground),bit_or(engaged)
         FROM unnest($1::bigint[],$2::bigint[],$3::integer[],$4::integer[])
           AS src(sid,window_slot,foreground,engaged)
         WHERE foreground<>0 GROUP BY sid,window_slot ORDER BY sid,window_slot
         ON CONFLICT(sid,window_slot) DO UPDATE SET
           foreground=rs_time.foreground | EXCLUDED.foreground,
           engaged=rs_time.engaged | EXCLUDED.engaged
         WHERE (EXCLUDED.foreground & ~rs_time.foreground)<>0
            OR (EXCLUDED.engaged & ~rs_time.engaged)<>0",
    )
    .bind(&sid)
    .bind(&window)
    .bind(&foreground)
    .bind(&engaged)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    let progress = sqlx::query(
        "INSERT INTO rs_edition(sid,edition,segments)
         SELECT sid,edition,bit_or(segments)
         FROM unnest($1::bigint[],$2::bigint[],$3::integer[])
           AS src(sid,edition,segments)
         WHERE segments<>0 GROUP BY sid,edition ORDER BY sid,edition
         ON CONFLICT(sid,edition) DO UPDATE SET
           segments=rs_edition.segments | EXCLUDED.segments
         WHERE (EXCLUDED.segments & ~rs_edition.segments)<>0",
    )
    .bind(&sid)
    .bind(&edition)
    .bind(&segments)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    Ok((time, progress))
}

async fn commit(conn: &mut PgConnection, claims: &[Claim]) -> (u64, u64) {
    let mut tx = conn.begin().await.unwrap();
    let writes = apply(&mut tx, claims).await.unwrap();
    tx.commit().await.unwrap();
    writes
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Oracle {
    foreground: BTreeSet<(i64, i64)>,
    engaged: BTreeSet<(i64, i64)>,
    segments: BTreeSet<(i64, i64, u32)>,
}

impl Oracle {
    fn time(&mut self, sid: i64, start: i64, foreground: i32, engaged: i32) {
        for bit in 0..30 {
            if foreground & (1 << bit) != 0 {
                self.foreground.insert((sid, start + i64::from(bit)));
            }
            if engaged & (1 << bit) != 0 {
                self.engaged.insert((sid, start + i64::from(bit)));
            }
        }
    }

    fn progress(&mut self, sid: i64, edition: i64, segments: i32) {
        for bit in 0..16_u32 {
            if segments & (1 << bit) != 0 {
                self.segments.insert((sid, edition, bit));
            }
        }
    }

    fn from_claims(claims: &[Claim]) -> Self {
        let mut oracle = Self::default();
        for c in claims {
            oracle.time(c.sid, c.window, c.foreground, c.engaged);
            oracle.progress(c.sid, c.edition, c.segments);
        }
        oracle
    }
}

async fn read(conn: &mut PgConnection) -> Oracle {
    let mut oracle = Oracle::default();
    let times: Vec<(i64, i64, i32, i32)> =
        sqlx::query_as("SELECT sid,window_slot,foreground,engaged FROM rs_time")
            .fetch_all(&mut *conn)
            .await
            .unwrap();
    for (sid, window, foreground, engaged) in times {
        oracle.time(sid, window, foreground, engaged);
    }
    let editions: Vec<(i64, i64, i32)> =
        sqlx::query_as("SELECT sid,edition,segments FROM rs_edition")
            .fetch_all(&mut *conn)
            .await
            .unwrap();
    for (sid, edition, segments) in editions {
        oracle.progress(sid, edition, segments);
    }
    oracle
}

async fn clear(owner: &mut PgConnection) {
    sqlx::query("TRUNCATE rs_time,rs_edition")
        .execute(owner)
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn reading_session_grouped_storage_is_atomic_and_replay_safe() {
    let fixture = Fixture::new(1).await;
    let schema = format!("fn_reading_{}", fixture.actor);
    let mut owner = fixture.flow_next_owner().await;
    install(&mut owner, &schema).await;
    let mut first = app(&schema).await;
    let mut second = app(&schema).await;

    assert!(admit(1, 1, &[0; 19]).is_none());
    let future = ReadingFrame::new(COMPLETED, 1, 1, 1).unwrap();
    assert!(admit(1, 1, &future.encode()).is_none());
    let stale = ReadingFrame::new(FIRST - 30, 0, 0, 1).unwrap();
    assert!(admit(1, 1, &stale.encode()).is_none());
    let progress_only = ReadingFrame::new(COMPLETED, 0, 0, 1).unwrap();
    assert!(admit(1, 1, &progress_only.encode()).is_some());

    let a = claim(1, 1, FIRST, 7, 3, 5);
    let b = claim(1, 2, FIRST, 6, 6, 8);
    let late = claim(1, 1, FIRST + 30, 9, 1, 16);
    assert_eq!(commit(&mut first, &[a]).await, (1, 1));
    first.close().await.unwrap();
    let mut first = app(&schema).await;
    assert_eq!(commit(&mut first, &[a]).await, (0, 0));
    let before = read(&mut second).await;
    // Fail the progress write after time changed: neither can commit.
    let mut tx = first.begin().await.unwrap();
    sqlx::query("SET LOCAL lock_timeout='100ms'")
        .execute(&mut *tx)
        .await
        .unwrap();
    let mut blocker = second.begin().await.unwrap();
    sqlx::query("LOCK TABLE rs_edition IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *blocker)
        .await
        .unwrap();
    assert!(apply(&mut tx, &[late]).await.is_err());
    tx.rollback().await.unwrap();
    blocker.rollback().await.unwrap();
    assert_eq!(read(&mut second).await, before);

    let left_claims = [b, late];
    let right_claims = [late, a, b];
    let (left, right) = tokio::join!(
        commit(&mut first, &left_claims),
        commit(&mut second, &right_claims)
    );
    assert!(left.0 + right.0 >= 1);
    first.close().await.unwrap();
    second.close().await.unwrap();
    let mut first = app(&schema).await;
    let expected = Oracle::from_claims(&[a, b, late]);
    assert_eq!(read(&mut first).await, expected);
    assert_eq!(commit(&mut first, &[late, b, a]).await, (0, 0));
    let after = read(&mut first).await;
    assert_eq!(after.foreground.len(), 5);
    assert_eq!(after.engaged.len(), 4);
    assert_eq!(after.segments.len(), 4);
    clear(&mut owner).await;
    signed_admission(&mut first).await;
    clear(&mut owner).await;

    let mut workload = Vec::new();
    for sid in 1..=256_i64 {
        for (edition, window, f, e, p) in [
            (1, FIRST, 1, 1, 1),
            (1, FIRST, 3, 1, 3),
            (2, FIRST, 6, 2, 4),
            (1, FIRST, 3, 1, 3),
            (2, FIRST + 30, 7, 3, 12),
            (2, FIRST + 30, 7, 7, 12),
            (1, FIRST, 1, 1, 1),
            (1, FIRST + 30, 0, 0, 16),
        ] {
            workload.push(claim(sid, edition, window, f, e, p));
        }
    }
    let expected = Oracle::from_claims(&workload);
    let mut writes = Vec::new();
    for batch in [1, MAX_BATCH] {
        clear(&mut owner).await;
        let wal_before = flow_next_storage::wal_position(&mut owner).await;
        let started = std::time::Instant::now();
        let mut affected = (0_u64, 0_u64);
        for chunk in workload.chunks(batch) {
            let n = commit(&mut first, chunk).await;
            affected.0 += n.0;
            affected.1 += n.1;
        }
        let micros = started.elapsed().as_micros();
        let wal = flow_next_storage::wal_since(&mut owner, &wal_before).await;
        assert_eq!(read(&mut first).await, expected);
        let physical: i64 = sqlx::query_scalar(
            "SELECT pg_total_relation_size('rs_time')+pg_total_relation_size('rs_edition')",
        )
        .fetch_one(&mut first)
        .await
        .unwrap();
        let transactions = workload.len().div_ceil(batch);
        writeln!(
            std::io::stdout().lock(),
            "FLOW_READING_SESSION_PG batch={batch} claims={} transactions={transactions} time_writes={} edition_writes={} foreground_slots={} engaged_slots={} segment_bits={} commit_us={micros} cluster_wal_bytes={wal} physical_bytes={physical}",
            workload.len(),
            affected.0,
            affected.1,
            expected.foreground.len(),
            expected.engaged.len(),
            expected.segments.len()
        )
        .unwrap();
        writes.push(affected);
    }
    assert_eq!(writes[0], (1280, 1280));
    assert_eq!(writes[1], (512, 512));
    for chunk in workload.chunks(MAX_BATCH) {
        assert_eq!(commit(&mut first, chunk).await, (0, 0));
    }
    assert_eq!(read(&mut first).await, expected);
    first.close().await.unwrap();
    for statement in ["DROP TABLE rs_time", "DROP TABLE rs_edition"] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut owner)
            .await
            .unwrap();
    }
    sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema}")))
        .execute(&mut owner)
        .await
        .unwrap();
    owner.close().await.unwrap();
    fixture.cleanup().await;
    writeln!(
        std::io::stdout().lock(),
        "FLOW_READING_SESSION_PG_OK logged=2 sessions=256 claims=2048 replay=true concurrency=true rollback=true reconnect=true"
    )
    .unwrap();
}

/// A real transaction clock, externally authorized synthetic scope and a
/// signed frame before the same atomic projection. No browser identity.
async fn signed_admission(conn: &mut PgConnection) {
    use tor_recommendations::domain::flow_engine::reading_session::grant::{
        GrantKey, GrantKeyring, Scope,
    };
    let mut tx = conn.begin().await.unwrap();
    let seconds: i64 =
        sqlx::query_scalar("SELECT floor(extract(epoch FROM transaction_timestamp()))::bigint")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    let now = u64::try_from(seconds).unwrap();
    let scope = Scope {
        session_id: 1001,
        edition_id: 2001,
        epoch: 1,
        binding: [8; 32],
        session_started_at: now - 120,
    };
    let ring = GrantKeyring::new(GrantKey::new(1, [9; 32]).unwrap(), None).unwrap();
    let (tag, grant) = ring.issue(scope, now - 90).unwrap();
    let slot = now / 30 - 1;
    let window = slot / WINDOW_SLOTS * WINDOW_SLOTS;
    let bit = 1 << (slot - window);
    let bytes = ReadingFrame::new(window, bit, bit, 1).unwrap().encode();
    let wrong = Scope { epoch: 2, ..scope };
    assert!(ring.admit(grant, &tag, wrong, now, &bytes).is_none());
    assert!(ring
        .admit(grant, &tag, scope, grant.expires_at(), &bytes)
        .is_none());
    let accepted = ring.admit(grant, &tag, scope, now, &bytes).unwrap();
    let (window, foreground, engaged, segments) = accepted.parts();
    let claim = Claim {
        sid: i64::try_from(scope.session_id).unwrap(),
        edition: i64::try_from(scope.edition_id).unwrap(),
        window: i64::try_from(window).unwrap(),
        foreground: i32::try_from(foreground).unwrap(),
        engaged: i32::try_from(engaged).unwrap(),
        segments: i32::from(segments),
    };
    assert_eq!(apply(&mut tx, &[claim]).await.unwrap(), (1, 1));
    assert_eq!(apply(&mut tx, &[claim]).await.unwrap(), (0, 0));
    tx.commit().await.unwrap();
    assert_eq!(read(conn).await, Oracle::from_claims(&[claim]));
    writeln!(
        std::io::stdout().lock(),
        "FLOW_READING_SESSION_SIGNED_PG_OK clock=transaction scope=true replay=true expiry=true"
    )
    .unwrap();
}

const IDLE_SECONDS: i64 = 1800;
const DETAIL_TTL: i64 = 72 * 3600;
const MAX_LIFECYCLE_BATCH: i64 = 256;
const MAX_EDITIONS: i64 = 512;

async fn install_lifecycle(owner: &mut PgConnection) {
    for statement in [
        "CREATE TABLE rs_session (
           sid bigint PRIMARY KEY CHECK(sid>0),
           epoch bigint NOT NULL CHECK(epoch>0),
           started_at bigint NOT NULL CHECK(started_at>=0),
           last_seen bigint NOT NULL CHECK(last_seen>=started_at),
           closed_at bigint CHECK(closed_at>=last_seen)
         )",
        "CREATE INDEX rs_session_idle ON rs_session(last_seen,sid)
         WHERE closed_at IS NULL",
        "CREATE INDEX rs_session_hard_end ON rs_session(started_at,sid)
         WHERE closed_at IS NULL",
        "CREATE INDEX rs_session_ttl ON rs_session(closed_at,sid)
         WHERE closed_at IS NOT NULL",
        "CREATE TABLE rs_daily (
           close_day bigint PRIMARY KEY,
           sessions bigint NOT NULL,
           foreground_slots bigint NOT NULL,
           engaged_slots bigint NOT NULL,
           edition_count bigint NOT NULL,
           segment_bits bigint NOT NULL
         )",
        "ALTER TABLE rs_time ADD FOREIGN KEY(sid)
         REFERENCES rs_session(sid) ON DELETE CASCADE",
        "ALTER TABLE rs_edition ADD FOREIGN KEY(sid)
         REFERENCES rs_session(sid) ON DELETE CASCADE",
        "GRANT SELECT,INSERT,UPDATE,DELETE ON rs_session TO tor_app",
        "GRANT SELECT,INSERT,UPDATE ON rs_daily TO tor_app",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut *owner)
            .await
            .unwrap();
    }
}

// Fixture clock is derived from one actual database timestamp and advanced
// deterministically. Real admission must resolve the signed scope and use
// a current database clock after locking the live row.
async fn apply_live(
    conn: &mut PgConnection,
    claim: Claim,
    epoch: i64,
    now: i64,
) -> Option<(u64, u64)> {
    let mut tx = conn.begin().await.unwrap();
    let allowed: Option<(i64, i64, i64, Option<i64>)> = sqlx::query_as(
        "SELECT epoch,started_at,last_seen,closed_at
         FROM rs_session WHERE sid=$1 FOR UPDATE",
    )
    .bind(claim.sid)
    .fetch_optional(&mut *tx)
    .await
    .unwrap();
    let Some((actual_epoch, started, seen, closed)) = allowed else {
        tx.rollback().await.unwrap();
        return None;
    };
    if actual_epoch != epoch
        || closed.is_some()
        || now < seen
        || now - seen >= IDLE_SECONDS
        || now - started >= 86400
    {
        tx.rollback().await.unwrap();
        return None;
    }
    let changed = apply_locked(&mut tx, claim, now).await;
    if changed.is_some() {
        tx.commit().await.unwrap();
    } else {
        tx.rollback().await.unwrap();
    }
    changed
}

// The caller owns the session row lock. Existing editions can be enriched
// even at capacity; an over-capacity new edition cannot mutate time either.
async fn apply_locked(
    tx: &mut Transaction<'_, Postgres>,
    claim: Claim,
    now: i64,
) -> Option<(u64, u64)> {
    if claim.segments != 0 {
        let allowed: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM rs_edition WHERE sid=$1 AND edition=$2)
             OR (SELECT count(*) FROM rs_edition WHERE sid=$1)<$3",
        )
        .bind(claim.sid)
        .bind(claim.edition)
        .bind(MAX_EDITIONS)
        .fetch_one(&mut **tx)
        .await
        .unwrap();
        if !allowed {
            return None;
        }
    }
    let changed = apply(tx, &[claim]).await.unwrap();
    // An exact repeat must not prolong the lifetime of an idle session.
    if changed != (0, 0) {
        sqlx::query("UPDATE rs_session SET last_seen=$2 WHERE sid=$1")
            .bind(claim.sid)
            .bind(now)
            .execute(&mut **tx)
            .await
            .unwrap();
    }
    Some(changed)
}

// All claims and finalization must take the same session row lock first.
// The daily cohort is the UTC day of finalization, NOT day of reading.
// Closing and adding the final totals share one transaction.
async fn close_batch(
    tx: &mut Transaction<'_, Postgres>,
    now: i64,
    limit: i64,
) -> Result<i64, sqlx::Error> {
    assert!((1..=MAX_LIFECYCLE_BATCH).contains(&limit));
    // Acquire the session locks in a separate statement. Under READ COMMITTED
    // the following statement gets a fresh snapshot of all committed masks,
    // including a writer that finished immediately before the lock was taken.
    let ids: Vec<i64> = sqlx::query_scalar(
        "SELECT sid FROM rs_session
         WHERE closed_at IS NULL
           AND (last_seen <= $1-1800 OR started_at <= $1-86400)
         ORDER BY last_seen,sid LIMIT $2 FOR UPDATE SKIP LOCKED",
    )
    .bind(now)
    .bind(limit)
    .fetch_all(&mut **tx)
    .await?;
    if ids.is_empty() {
        return Ok(0);
    }
    sqlx::query_scalar(
        "WITH closed AS (
           UPDATE rs_session SET closed_at=$1
           WHERE sid=ANY($2::bigint[]) RETURNING sid,closed_at
         ), rollup AS (
           INSERT INTO rs_daily(close_day,sessions,foreground_slots,
                                engaged_slots,edition_count,segment_bits)
           SELECT closed_at/86400,count(*),
             coalesce(sum(t.foreground),0)::bigint,
             coalesce(sum(t.engaged),0)::bigint,
             coalesce(sum(p.editions),0)::bigint,
             coalesce(sum(p.segments),0)::bigint
           FROM closed c
           LEFT JOIN LATERAL (
             SELECT sum(bit_count(foreground::bit(32))) AS foreground,
                    sum(bit_count(engaged::bit(32))) AS engaged
             FROM rs_time WHERE sid=c.sid
           ) t ON true
           LEFT JOIN LATERAL (
             SELECT count(*) AS editions,
                    sum(bit_count(segments::bit(32))) AS segments
             FROM rs_edition WHERE sid=c.sid
           ) p ON true
           GROUP BY closed_at/86400
           ON CONFLICT(close_day) DO UPDATE SET
             sessions=rs_daily.sessions+EXCLUDED.sessions,
             foreground_slots=rs_daily.foreground_slots+EXCLUDED.foreground_slots,
             engaged_slots=rs_daily.engaged_slots+EXCLUDED.engaged_slots,
             edition_count=rs_daily.edition_count+EXCLUDED.edition_count,
             segment_bits=rs_daily.segment_bits+EXCLUDED.segment_bits
           RETURNING close_day
         ) SELECT count(*) FROM closed",
    )
    .bind(now)
    .bind(&ids)
    .fetch_one(&mut **tx)
    .await
}

async fn prune_batch(conn: &mut PgConnection, now: i64, limit: i64) -> u64 {
    assert!((1..=MAX_LIFECYCLE_BATCH).contains(&limit));
    sqlx::query(
        "WITH candidates AS (
           SELECT sid FROM rs_session
           WHERE closed_at <= $1 ORDER BY closed_at,sid
           LIMIT $2 FOR UPDATE SKIP LOCKED
         ) DELETE FROM rs_session s USING candidates c WHERE s.sid=c.sid",
    )
    .bind(now - DETAIL_TTL)
    .bind(limit)
    .execute(conn)
    .await
    .unwrap()
    .rows_affected()
}

async fn daily(conn: &mut PgConnection) -> (i64, i64, i64, i64, i64) {
    sqlx::query_as(
        "SELECT coalesce(sum(sessions),0)::bigint,
                coalesce(sum(foreground_slots),0)::bigint,
                coalesce(sum(engaged_slots),0)::bigint,
                coalesce(sum(edition_count),0)::bigint,
                coalesce(sum(segment_bits),0)::bigint
         FROM rs_daily",
    )
    .fetch_one(conn)
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn reading_session_lifecycle_closes_once_and_prunes_bounded_details() {
    let fixture = Fixture::new(1).await;
    let schema = format!("fn_reading_lifecycle_{}", fixture.actor);
    let mut owner = fixture.flow_next_owner().await;
    install(&mut owner, &schema).await;
    install_lifecycle(&mut owner).await;
    let mut first = app(&schema).await;
    let mut second = app(&schema).await;
    let now: i64 =
        sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp()))::bigint")
            .fetch_one(&mut first)
            .await
            .unwrap();
    sqlx::query(
        "INSERT INTO rs_session(sid,epoch,started_at,last_seen)
         VALUES (1,1,$1,$1),(2,1,$1,$1),(3,1,$1-86399,$1)",
    )
    .bind(now)
    .execute(&mut first)
    .await
    .unwrap();

    let a = claim(1, 1, FIRST, 7, 3, 5);
    let b = claim(1, 2, FIRST, 6, 6, 8);
    let c = claim(2, 1, FIRST, 1, 1, 1);
    let d = claim(3, 1, FIRST, 1, 0, 1);
    assert_eq!(apply_live(&mut first, a, 1, now).await, Some((1, 1)));
    assert_eq!(apply_live(&mut first, b, 2, now).await, None);
    assert_eq!(apply_live(&mut first, b, 1, now).await, Some((1, 1)));
    assert_eq!(apply_live(&mut first, c, 1, now).await, Some((1, 1)));
    assert_eq!(apply_live(&mut first, d, 1, now).await, Some((1, 1)));
    assert_eq!(apply_live(&mut first, a, 1, now + 1799).await, Some((0, 0)));
    let cutoff = now + IDLE_SECONDS;
    assert_eq!(apply_live(&mut first, a, 1, cutoff).await, None);
    assert_eq!(apply_live(&mut first, d, 1, now + 1).await, None);
    let expected = Oracle::from_claims(&[a, b, c, d]);
    assert_eq!(read(&mut first).await, expected);

    // A worker that loses the transaction cannot publish final totals.
    let mut tx = first.begin().await.unwrap();
    assert_eq!(close_batch(&mut tx, cutoff, 1).await.unwrap(), 1);
    tx.rollback().await.unwrap();
    assert_eq!(daily(&mut first).await, (0, 0, 0, 0, 0));

    // Hold a writer's session lock. A closing worker skips that row,
    // commits another candidate and can take the locked row later.
    let mut writer = first.begin().await.unwrap();
    sqlx::query("SELECT sid FROM rs_session WHERE sid=1 FOR UPDATE")
        .execute(&mut *writer)
        .await
        .unwrap();
    let mut right = second.begin().await.unwrap();
    assert_eq!(close_batch(&mut right, cutoff, 1).await.unwrap(), 1);
    right.commit().await.unwrap();
    let still_open: bool =
        sqlx::query_scalar("SELECT closed_at IS NULL FROM rs_session WHERE sid=1")
            .fetch_one(&mut *writer)
            .await
            .unwrap();
    assert!(still_open);
    writer.commit().await.unwrap();

    let mut tx = first.begin().await.unwrap();
    assert_eq!(close_batch(&mut tx, cutoff, 1).await.unwrap(), 1);
    tx.commit().await.unwrap();

    let mut tx = first.begin().await.unwrap();
    assert_eq!(close_batch(&mut tx, cutoff, 1).await.unwrap(), 1);
    assert_eq!(close_batch(&mut tx, cutoff, 1).await.unwrap(), 0);
    tx.commit().await.unwrap();
    let totals = (
        3,
        i64::try_from(expected.foreground.len()).unwrap(),
        i64::try_from(expected.engaged.len()).unwrap(),
        4,
        i64::try_from(expected.segments.len()).unwrap(),
    );
    assert_eq!(daily(&mut first).await, totals);
    assert_eq!(apply_live(&mut first, a, 1, cutoff + 1).await, None);

    let expiry = cutoff + DETAIL_TTL;
    assert_eq!(prune_batch(&mut first, expiry - 1, 1).await, 0);
    for _ in 0..3 {
        assert_eq!(prune_batch(&mut first, expiry, 1).await, 1);
    }
    assert_eq!(prune_batch(&mut first, expiry, 1).await, 0);
    assert_eq!(read(&mut first).await, Oracle::default());
    assert_eq!(daily(&mut first).await, totals);
    assert_eq!(apply_live(&mut first, a, 1, expiry + 1).await, None);

    first.close().await.unwrap();
    second.close().await.unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
        .execute(&mut owner)
        .await
        .unwrap();
    owner.close().await.unwrap();
    fixture.cleanup().await;
    writeln!(
        std::io::stdout().lock(),
        "FLOW_READING_SESSION_LIFECYCLE_OK sessions=3 rollback=true ttl=true bounded=true"
    )
    .unwrap();
}

/// A disposable trusted issuer table. The ingestion role can look up an
/// opaque grant but cannot create or change its metadata.
async fn install_grants(owner: &mut PgConnection) {
    for statement in [
        "CREATE TABLE rs_grant (
           tag bytea PRIMARY KEY CHECK(octet_length(tag)=32),
           sid bigint NOT NULL REFERENCES rs_session(sid) ON DELETE CASCADE,
           edition bigint NOT NULL CHECK(edition>0),
           epoch bigint NOT NULL CHECK(epoch>0),
           binding bytea NOT NULL CHECK(octet_length(binding)=32),
           started_at bigint NOT NULL CHECK(started_at>=0),
           key_id bigint NOT NULL CHECK(key_id BETWEEN 1 AND 4294967295),
           issued_at bigint NOT NULL CHECK(issued_at>=started_at),
           expires_at bigint NOT NULL CHECK(expires_at>issued_at)
         )",
        "CREATE INDEX rs_grant_session ON rs_grant(sid)",
        "GRANT SELECT ON rs_grant TO tor_app",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut *owner)
            .await
            .unwrap();
    }
}

async fn persist_grant(
    owner: &mut PgConnection,
    tag: tor_recommendations::domain::flow_engine::reading_session::grant::Tag,
    grant: tor_recommendations::domain::flow_engine::reading_session::grant::Grant,
) {
    let record = grant.record();
    sqlx::query(
        "INSERT INTO rs_grant(tag,sid,edition,epoch,binding,started_at,key_id,issued_at,expires_at)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)",
    )
    .bind(tag.as_slice())
    .bind(i64::try_from(record.scope.session_id).unwrap())
    .bind(i64::try_from(record.scope.edition_id).unwrap())
    .bind(i64::try_from(record.scope.epoch).unwrap())
    .bind(record.scope.binding.as_slice())
    .bind(i64::try_from(record.scope.session_started_at).unwrap())
    .bind(i64::from(record.key_id))
    .bind(i64::try_from(record.issued_at).unwrap())
    .bind(i64::try_from(record.expires_at).unwrap())
    .execute(&mut *owner)
    .await
    .unwrap();
}

/// Resolve only the opaque tag from the request. Binding and current epoch
/// come from trusted server context. Issuance/revocation must take the same
/// session lock before changing grant rows. No browser-supplied scope.
async fn apply_signed_live(
    conn: &mut PgConnection,
    ring: &tor_recommendations::domain::flow_engine::reading_session::grant::GrantKeyring,
    live_binding: [u8; 32],
    live_epoch: u64,
    bytes: &[u8],
) -> Option<(u64, u64)> {
    use tor_recommendations::domain::flow_engine::reading_session::{
        grant::{Grant, GrantRecord, Scope},
        transport::SignedFrame,
    };
    let packet = SignedFrame::decode(bytes)?;
    let mut tx = conn.begin().await.unwrap();
    let sid: i64 = sqlx::query_scalar("SELECT sid FROM rs_grant WHERE tag=$1")
        .bind(packet.tag.as_slice())
        .fetch_optional(&mut *tx)
        .await
        .unwrap()?;
    let row: Option<(i64, i64, i64, Option<i64>)> = sqlx::query_as(
        "SELECT epoch,started_at,last_seen,closed_at
         FROM rs_session WHERE sid=$1 FOR UPDATE",
    )
    .bind(sid)
    .fetch_optional(&mut *tx)
    .await
    .unwrap();
    let (epoch, started, seen, closed) = row?;
    // Re-resolve the immutable issuer record under the live session lock.
    let row: Option<(i64, i64, Vec<u8>, i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT edition,epoch,binding,started_at,key_id,issued_at,expires_at
         FROM rs_grant WHERE tag=$1 AND sid=$2",
    )
    .bind(packet.tag.as_slice())
    .bind(sid)
    .fetch_optional(&mut *tx)
    .await
    .unwrap();
    let (edition, grant_epoch, binding, grant_started, key_id, issued, expires) = row?;
    let scope = Scope {
        session_id: u64::try_from(sid).ok()?,
        edition_id: u64::try_from(edition).ok()?,
        epoch: u64::try_from(grant_epoch).ok()?,
        binding: binding.try_into().ok()?,
        session_started_at: u64::try_from(grant_started).ok()?,
    };
    let grant = Grant::restore(GrantRecord {
        scope,
        key_id: u32::try_from(key_id).ok()?,
        issued_at: u64::try_from(issued).ok()?,
        expires_at: u64::try_from(expires).ok()?,
    })?;
    let now: i64 =
        sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp()))::bigint")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    if closed.is_some()
        || now < seen
        || now - seen >= IDLE_SECONDS
        || now - started >= 86400
        || u64::try_from(epoch).ok()? != live_epoch
    {
        return None;
    }
    let live_scope = Scope {
        epoch: live_epoch,
        binding: live_binding,
        session_started_at: u64::try_from(started).ok()?,
        ..scope
    };
    let frame = ring.admit(
        grant,
        &packet.tag,
        live_scope,
        u64::try_from(now).ok()?,
        &packet.frame.encode(),
    )?;
    let (window, foreground, engaged, segments) = frame.parts();
    let claim = Claim {
        sid,
        edition,
        window: i64::try_from(window).ok()?,
        foreground: i32::try_from(foreground).ok()?,
        engaged: i32::try_from(engaged).ok()?,
        segments: i32::from(segments),
    };
    let changed = apply_locked(&mut tx, claim, now).await?;
    tx.commit().await.unwrap();
    Some(changed)
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn reading_session_signed_live_admission_caps_edition_state() {
    use tor_recommendations::domain::flow_engine::reading_session::grant::{
        GrantKey, GrantKeyring, Scope,
    };
    let fixture = Fixture::new(1).await;
    let schema = format!("fn_reading_signed_{}", fixture.actor);
    let mut owner = fixture.flow_next_owner().await;
    install(&mut owner, &schema).await;
    install_lifecycle(&mut owner).await;
    install_grants(&mut owner).await;
    let mut conn = app(&schema).await;
    let now: i64 =
        sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp()))::bigint")
            .fetch_one(&mut conn)
            .await
            .unwrap();
    sqlx::query(
        "INSERT INTO rs_session(sid,epoch,started_at,last_seen)
         VALUES(1,1,$1-120,$1-120)",
    )
    .bind(now)
    .execute(&mut conn)
    .await
    .unwrap();
    let scope = Scope {
        session_id: 1,
        edition_id: 1,
        epoch: 1,
        binding: [9; 32],
        session_started_at: u64::try_from(now - 120).unwrap(),
    };
    let ring = GrantKeyring::new(GrantKey::new(1, [7; 32]).unwrap(), None).unwrap();
    let (tag, grant) = ring.issue(scope, u64::try_from(now - 90).unwrap()).unwrap();
    persist_grant(&mut owner, tag, grant).await;
    let slot = u64::try_from(now).unwrap() / 30 - 1;
    let window = slot / WINDOW_SLOTS * WINDOW_SLOTS;
    let bit = 1 << (slot - window);
    use tor_recommendations::domain::flow_engine::reading_session::transport::SignedFrame;
    let frame = ReadingFrame::new(window, bit, bit, 1).unwrap();
    let bytes = SignedFrame { tag, frame }.encode();
    assert_eq!(
        apply_signed_live(&mut conn, &ring, scope.binding, scope.epoch, &bytes[..51]).await,
        None
    );
    let mut forged = bytes;
    forged[1] ^= 1;
    assert_eq!(
        apply_signed_live(&mut conn, &ring, scope.binding, scope.epoch, &forged).await,
        None
    );
    assert_eq!(
        apply_signed_live(&mut conn, &ring, [8; 32], scope.epoch, &bytes).await,
        None
    );
    assert_eq!(read(&mut conn).await, Oracle::default());
    // Drop the original connection and rotate the keyring. The stored
    // issuer record, not an in-memory Grant, authorizes a valid replay.
    conn.close().await.unwrap();
    let mut conn = app(&schema).await;
    let ring = GrantKeyring::new(
        GrantKey::new(2, [8; 32]).unwrap(),
        Some(GrantKey::new(1, [7; 32]).unwrap()),
    )
    .unwrap();
    assert_eq!(
        apply_signed_live(&mut conn, &ring, scope.binding, scope.epoch, &bytes).await,
        Some((1, 1))
    );
    assert_eq!(
        apply_signed_live(&mut conn, &ring, scope.binding, scope.epoch, &bytes).await,
        Some((0, 0))
    );
    // Fill the remaining edition budget using only disposable fixture data.
    sqlx::query(
        "INSERT INTO rs_edition(sid,edition,segments)
         SELECT 1,edition,1 FROM generate_series(2::bigint,$1) edition",
    )
    .bind(MAX_EDITIONS)
    .execute(&mut conn)
    .await
    .unwrap();
    let outside = Scope {
        edition_id: u64::try_from(MAX_EDITIONS + 1).unwrap(),
        ..scope
    };
    let (other_tag, other_grant) = ring
        .issue(outside, u64::try_from(now - 90).unwrap())
        .unwrap();
    persist_grant(&mut owner, other_tag, other_grant).await;
    let before = read(&mut conn).await;
    let outside_bytes = SignedFrame {
        tag: other_tag,
        frame,
    }
    .encode();
    assert_eq!(
        apply_signed_live(&mut conn, &ring, outside.binding, outside.epoch, &outside_bytes)
            .await,
        None
    );
    assert_eq!(read(&mut conn).await, before);
    let enrich = SignedFrame {
        tag,
        frame: ReadingFrame::new(window, bit, bit, 3).unwrap(),
    }
    .encode();
    assert_eq!(
        apply_signed_live(&mut conn, &ring, scope.binding, scope.epoch, &enrich).await,
        Some((0, 1))
    );
    // The request role cannot mint a grant or modify a stored expiry.
    assert!(sqlx::query("UPDATE rs_grant SET expires_at=expires_at+1")
        .execute(&mut conn)
        .await
        .is_err());
    let mut revoke = owner.begin().await.unwrap();
    sqlx::query("SELECT sid FROM rs_session WHERE sid=1 FOR UPDATE")
        .fetch_one(&mut *revoke)
        .await
        .unwrap();
    sqlx::query("DELETE FROM rs_grant WHERE tag=$1")
        .bind(other_tag.as_slice())
        .execute(&mut *revoke)
        .await
        .unwrap();
    revoke.commit().await.unwrap();
    assert_eq!(
        apply_signed_live(&mut conn, &ring, outside.binding, outside.epoch, &outside_bytes)
            .await,
        None
    );
    sqlx::query("UPDATE rs_session SET epoch=2 WHERE sid=1")
        .execute(&mut conn)
        .await
        .unwrap();
    assert_eq!(
        apply_signed_live(&mut conn, &ring, scope.binding, scope.epoch, &bytes).await,
        None
    );
    conn.close().await.unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
        .execute(&mut owner)
        .await
        .unwrap();
    owner.close().await.unwrap();
    fixture.cleanup().await;
    writeln!(
        std::io::stdout().lock(),
        "FLOW_READING_SESSION_SIGNED_LIVE_OK epoch=true cap=512 replay=true durable_grant=true"
    )
    .unwrap();
}
