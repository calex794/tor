//! Diagnostic compact publication witness. The protocol mirrors accepted #1877;
//! the actual production Cache and its fallback admission policy are unchanged.
use super::*;
use std::sync::Weak;
use tokio::{
    sync::{Mutex, oneshot},
    task::{JoinHandle, JoinSet},
};

const REFRESH_INTERVAL: Duration = Duration::from_secs(1);

struct Published {
    token: Token,
    index: Candidate,
}

#[derive(Default)]
struct Slot {
    current: Option<Arc<Published>>,
    retired: Weak<Published>,
    next_refresh: Option<Instant>,
}

#[derive(Clone, Default)]
struct Publication {
    slot: Arc<Mutex<Slot>>,
    gate: Arc<Mutex<()>>,
}

// Only the test controls this pause, after the RR capture is committed.
// No lock or database checkout is retained across it.
struct Pause {
    captured: oneshot::Sender<i64>,
    resume: oneshot::Receiver<()>,
}

enum Captured {
    Full(Vec<Book>),
    Delta(Vec<(u64, Option<Book>)>),
}

async fn load(
    pool: &PgPool,
    old: Option<Arc<Published>>,
    pause: Option<Pause>,
) -> Result<(Published, Option<Route>), EditorialError> {
    let started = Instant::now();
    let mut tx = pool.begin().await?;
    limits(&mut tx, true).await?;
    sqlx::query("SET LOCAL statement_timeout='5s'")
        .execute(&mut *tx).await?;
    let now = try_token(&mut tx).await?;
    let (capture, route) = if let Some(base) = &old {
        let (route, keys) = try_plan(&mut tx, base.token, now).await?;
        if route == Route::Delta {
            let edits = try_changed(&mut tx, &keys).await?;
            let removed = edits.iter().filter(|(id, _)| {
                base.index.source.get(PackedEntry::key(*id)).is_some()
            }).count();
            let added = edits.iter().filter(|(_, b)| b.is_some()).count();
            if base.index.source.len() - removed + added > MAX_SOURCE {
                return Err(EditorialError::Unavailable);
            }
            (Captured::Delta(edits), Some(route))
        } else {
            (Captured::Full(try_full(&mut tx).await?), Some(route))
        }
    } else {
        (Captured::Full(try_full(&mut tx).await?), None)
    };
    tx.commit().await?;
    let capture_us = started.elapsed().as_micros();
    if let Some(pause) = pause {
        pause.captured.send(now.0).map_err(|_| EditorialError::Unavailable)?;
        pause.resume.await.map_err(|_| EditorialError::Unavailable)?;
    }

    // Real capture is over; CPU work holds neither a PG checkout nor the
    // publication state lock. The outer detached task still owns singleflight.
    let index = tokio::task::spawn_blocking(move || {
        match capture {
            Captured::Full(books) => Candidate::build(&books),
            Captured::Delta(edits) => old.expect("delta base").index.updated_mode(&edits, true).0,
        }
    }).await.map_err(|_| EditorialError::Unavailable)?;
    let bytes = index.logical_bytes();
    if index.source.len() > MAX_SOURCE || bytes > EXISTING_BYTES {
        return Err(EditorialError::Unavailable);
    }
    println!("HOME_MATRAS_PUBLICATION_LOAD route={route:?} revision={} capture_us={capture_us} logical_bytes={bytes}", now.0);
    Ok((Published { token: now, index }, route))
}

impl Publication {
    fn refresh(
        &self,
        pool: &PgPool,
        observed: Option<Token>,
        pause: Option<Pause>,
    ) -> Option<JoinHandle<Result<Option<Route>, EditorialError>>> {
        let permit = self.gate.clone().try_lock_owned().ok()?;
        let base = {
            let mut slot = self.slot.try_lock().ok()?;
            if slot.current.as_ref().map(|g| g.token) != observed
                || slot.retired.strong_count() != 0
                || slot.next_refresh.is_some_and(|next| Instant::now() < next)
            {
                return None;
            }
            slot.next_refresh = Some(Instant::now() + REFRESH_INTERVAL);
            slot.current.clone()
        };
        let pool = pool.clone();
        let state = self.slot.clone();
        Some(tokio::spawn(async move {
            let _permit = permit;
            let (next, route) = load(&pool, base, pause).await?;
            let next = Arc::new(next);
            let old = {
                let mut slot = state.lock().await;
                if slot.current.as_ref().map(|g| g.token) != observed
                    || slot.retired.strong_count() != 0
                {
                    return Err(EditorialError::Unavailable);
                }
                let old = slot.current.replace(next);
                slot.retired = old.as_ref().map_or_else(Weak::new, Arc::downgrade);
                old
            };
            // Release old ownership outside the state mutex; gate still held.
            drop(old);
            Ok(route)
        }))
    }

    async fn settled(&self) -> Arc<Published> {
        let _gate = tokio::time::timeout(Duration::from_secs(30), self.gate.lock())
            .await.expect("publication completion deadline");
        self.slot.lock().await.current.as_ref().expect("published generation").clone()
    }

    async fn allow_refresh(&self) {
        self.slot.lock().await.next_refresh = None;
    }

    // Direct candidate probe: None is a miss/stale token, never a successful
    // empty shelf. Tests explicitly drive refresh and H0 fallback separately.
    async fn probe(
        &self,
        pool: &PgPool,
        viewer: Option<&LiveViewer>,
    ) -> Result<Option<Vec<PgRow>>, EditorialError> {
        let current = self.slot.try_lock().map_err(|_| EditorialError::Unavailable)?
            .current.clone();
        let Some(current) = current else { return Ok(None); };
        let mut tx = pool.begin().await?;
        limits(&mut tx, true).await?;
        let rows = read_generation(&mut tx, &current, viewer).await?;
        tx.commit().await?;
        Ok(rows)
    }
}

async fn read_generation(
    tx: &mut Transaction<'_, Postgres>,
    generation: &Published,
    viewer: Option<&LiveViewer>,
) -> Result<Option<Vec<PgRow>>, EditorialError> {
    let user = viewer.map(|v| v.user_id);
    let digest = viewer.map(|v| v.session_digest.as_slice());
    let (rev, stamp, valid, level, bucket, hidden): Authority =
        sqlx::query_as(include_str!("../../../../../authority.sql"))
            .bind(user).bind(digest).fetch_one(&mut **tx).await?;
    if !valid {
        return Ok(Some(Vec::new()));
    }
    if !generation.token.permits(rev, stamp) {
        return Ok(None);
    }
    if hidden.len() > 4096 || !(0..=2).contains(&level) || bucket < 0 {
        return Err(EditorialError::Unavailable);
    }
    let ids = selected(&generation.index, level, bucket, &hidden);
    if ids.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let keys: Vec<_> = ids.keys().copied().collect();
    let rows = sqlx::query(HYDRATE).bind(user).bind(digest).bind(&keys)
        .fetch_all(&mut **tx).await?;
    verify(&rows, ids)?;
    Ok(Some(rows))
}

async fn finish(task: JoinHandle<Result<Option<Route>, EditorialError>>) -> Option<Route> {
    tokio::time::timeout(Duration::from_secs(30), task)
        .await.expect("refresh deadline").expect("refresh task panicked").unwrap()
}

fn includes(rows: &[PgRow], id: i64) -> bool {
    rows.iter().any(|r| r.get::<i64, _>("book_id") == id)
}

async fn hold(pool: &PgPool, id: i64) {
    let result = sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1 AND NOT admin_hold")
        .bind(id).execute(pool).await.unwrap();
    assert_eq!(result.rows_affected(), 1);
}

async fn revision(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT revision FROM public.home_rank_epoch WHERE singleton")
        .fetch_one(pool).await.unwrap()
}

async fn fallback_excludes(pool: &PgPool, ids: &[i64]) {
    // Diagnostic oracle/fallback query budget only; no runtime budget or
    // fallback permit policy is changed by this experiment.
    let mut tx = read_tx(pool).await;
    let rows = super::super::super::super::super::super::super::PgEditorial::sql_home_rows_in(&mut tx, None)
        .await.unwrap();
    assert!(!rows.is_empty());
    assert!(ids.iter().all(|&id| !includes(&rows, id)));
    tx.commit().await.unwrap();
}

async fn oracle(
    pool: &PgPool,
    generation: &Published,
    member: &LiveViewer,
    excluded: &[i64],
) {
    let mut tx = read_tx(pool).await;
    let now = try_token(&mut tx).await.unwrap();
    assert!(generation.token.permits(now.0, now.1));
    let books = try_full(&mut tx).await.unwrap();
    check_source(&books, &generation.index);
    assert_eq!(generation.index.logical_bytes(), generation.index.bytes(&mut HashSet::new()));
    assert!(generation.index.logical_bytes() <= EXISTING_BYTES);
    for reader in [None, Some(member)] {
        let rows = read_generation(&mut tx, generation, reader).await.unwrap().expect("live hit");
        let original = super::super::super::super::super::super::super::PgEditorial::sql_home_rows_in(&mut tx, reader)
            .await.unwrap();
        assert_eq!(row_fields(&rows), row_fields(&original));
        assert!(excluded.iter().all(|&id| !includes(&rows, id)));
    }
    tx.commit().await.unwrap();
}

async fn warm_readers(cache: &Publication, pool: &PgPool, member: &LiveViewer, excluded: &[i64]) {
    let mut tasks = JoinSet::new();
    for i in 0..8 {
        let cache = cache.clone();
        let pool = pool.clone();
        let member = member.clone();
        let excluded = excluded.to_vec();
        tasks.spawn(async move {
            let viewer = (i % 2 == 1).then_some(&member);
            let rows = cache.probe(&pool, viewer).await.unwrap().expect("valid hit during refresh");
            assert_eq!(rows.len(), MAX_CANDIDATES);
            assert!(excluded.iter().all(|&id| !includes(&rows, id)));
        });
    }
    tokio::time::timeout(Duration::from_secs(15), async {
        while let Some(result) = tasks.join_next().await {
            result.unwrap();
        }
    }).await.expect("readers must finish independently of paused refresh");
}

#[tokio::test]
#[ignore = "only exact disposable journal publication CI fixture"]
async fn compact_publication_concurrent_readers_and_writers() {
    let n = guard();
    let pool = PgPoolOptions::new().max_connections(6)
        .acquire_timeout(Duration::from_secs(15)).connect(DSN).await.unwrap();
    let role: String = sqlx::query_scalar("SELECT current_database()||'|'||current_user")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(role, "tor_ci|tor_app");
    let (id, digest): (i64, Vec<u8>) = sqlx::query_as(
        "SELECT u.id,s.token_hash FROM users u JOIN sessions s ON s.user_id=u.id
         WHERE u.email_normalized='home-load-reader-1@example.invalid'")
        .fetch_one(&pool).await.unwrap();
    let member = LiveViewer { user_id: id, session_digest: digest.try_into().unwrap() };
    let invalid = LiveViewer { user_id: id, session_digest: [0; 32] };
    let cache = Publication::default();
    assert!(cache.probe(&pool, None).await.unwrap().is_none());
    assert_eq!(finish(cache.refresh(&pool, None, None).unwrap()).await, None);
    let mut first = cache.settled().await;
    assert_eq!(first.index.source.len(), n);

    // Keep deterministic delta scenarios away from the real time edge.
    // Wait only inside this diagnostic test, never extend the token.
    let wall: i64 = sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp())*1000000)::bigint")
        .fetch_one(&pool).await.unwrap();
    if first.token.2.saturating_sub(wall) < 90_000_000 {
        let wait = first.token.2.saturating_sub(wall).max(0) as u64;
        tokio::time::sleep(Duration::from_micros(wait + 100_000)).await;
        cache.allow_refresh().await;
        finish(cache.refresh(&pool, Some(first.token), None).unwrap()).await;
        first = cache.settled().await;
        assert!(cache.slot.lock().await.retired.upgrade().is_none());
    }
    oracle(&pool, &first, &member, &[]).await;

    // Pause before capture by occupying the only loader checkout.
    let blocked = PgPoolOptions::new().max_connections(1)
        .acquire_timeout(Duration::from_secs(20)).connect(DSN).await.unwrap();
    let checkout = blocked.acquire().await.unwrap();
    let (captured_tx, captured_rx) = oneshot::channel();
    let (resume_tx, resume_rx) = oneshot::channel();
    cache.allow_refresh().await;
    let task = cache.refresh(&blocked, Some(first.token), Some(Pause {
        captured: captured_tx, resume: resume_rx,
    })).unwrap();
    assert!(cache.gate.try_lock().is_err());
    assert!(Arc::ptr_eq(cache.slot.try_lock().unwrap().current.as_ref().unwrap(), &first));
    warm_readers(&cache, &pool, &member, &[]).await;
    assert!(cache.gate.try_lock().is_err());
    assert!(cache.refresh(&pool, Some(first.token), None).is_none());
    println!("HOME_MATRAS_PUBLICATION_CASE warm_readers_during_blocked_capture=8");

    // Establish a real reader snapshot BEFORE a committed visibility change.
    let mut old_tx = read_tx(&pool).await;
    let before = try_token(&mut old_tx).await.unwrap();
    assert!(first.token.permits(before.0, before.1));
    let old_rows = read_generation(&mut old_tx, &first, None).await.unwrap().unwrap();
    let mut ids = old_rows.iter().map(|r| r.get::<i64, _>("book_id"));
    let a = ids.next().unwrap();
    let b = ids.next().unwrap();
    assert_ne!(a, b);
    hold(&pool, a).await;
    assert_eq!(revision(&pool).await, first.token.0 + 1);
    let historical = read_generation(&mut old_tx, &first, None).await.unwrap().unwrap();
    assert_eq!(row_fields(&old_rows), row_fields(&historical));
    assert!(includes(&historical, a));
    assert!(cache.probe(&pool, None).await.unwrap().is_none());
    assert!(cache.probe(&pool, Some(&invalid)).await.unwrap().unwrap().is_empty());
    fallback_excludes(&pool, &[a]).await;
    old_tx.commit().await.unwrap();
    println!("HOME_MATRAS_PUBLICATION_CASE old_rr_valid_fresh_token_rejected");

    // Commit a second writer AFTER capture has committed but before publish.
    // An obsolete build may publish, but it must never be accepted by fresh
    // authority, and must not hide a missing revision on recovery.
    drop(checkout);
    let captured = tokio::time::timeout(Duration::from_secs(15), captured_rx)
        .await.expect("capture completion").unwrap();
    assert_eq!(captured, first.token.0 + 1);
    hold(&pool, b).await;
    assert_eq!(revision(&pool).await, captured + 1);
    assert!(cache.slot.try_lock().is_ok());
    resume_tx.send(()).unwrap();
    assert_eq!(finish(task).await, Some(Route::Delta));
    let second = cache.settled().await;
    assert_eq!(second.token.0, captured);
    assert!(Arc::ptr_eq(&cache.slot.lock().await.retired.upgrade().unwrap(), &first));
    assert!(cache.probe(&pool, None).await.unwrap().is_none());
    fallback_excludes(&pool, &[a, b]).await;
    assert!(first.index.source.get(PackedEntry::key(a as u64)).unwrap().book().public);
    assert!(!second.index.source.get(PackedEntry::key(a as u64)).unwrap().book().public);
    assert!(second.index.source.get(PackedEntry::key(b as u64)).unwrap().book().public);

    // A held old root forbids a third complete generation, even on a new
    // epoch and with cooldown explicitly cleared.
    cache.allow_refresh().await;
    assert!(cache.refresh(&pool, Some(second.token), None).is_none());
    assert!(cache.gate.try_lock().is_ok());
    drop(first);
    assert!(cache.slot.lock().await.retired.upgrade().is_none());
    assert_eq!(finish(cache.refresh(&pool, Some(second.token), None).unwrap()).await, Some(Route::Delta));
    let third = cache.settled().await;
    assert_eq!(third.token.0, captured + 1);
    drop(second);
    assert!(cache.slot.lock().await.retired.upgrade().is_none());
    oracle(&pool, &third, &member, &[a, b]).await;
    warm_readers(&cache, &pool, &member, &[a, b]).await;
    println!("HOME_MATRAS_PUBLICATION_CASE stale_capture_rejected_retention_and_catchup");

    // A failed checkout must preserve the published pointer and release
    // singleflight, while the stale reader still goes to live SQL.
    let rows = cache.probe(&pool, None).await.unwrap().unwrap();
    let c = rows[0].get::<i64, _>("book_id");
    hold(&pool, c).await;
    let closed = PgPoolOptions::new().connect_lazy(DSN).unwrap();
    closed.close().await;
    cache.allow_refresh().await;
    let failed = cache.refresh(&closed, Some(third.token), None).unwrap();
    assert!(failed.await.unwrap().is_err());
    assert!(Arc::ptr_eq(&third, &cache.settled().await));
    assert!(cache.slot.lock().await.next_refresh.is_some());
    cache.slot.lock().await.next_refresh = Some(Instant::now() + Duration::from_secs(60));
    assert!(cache.refresh(&pool, Some(third.token), None).is_none());
    assert!(cache.probe(&pool, None).await.unwrap().is_none());
    fallback_excludes(&pool, &[a, b, c]).await;
    cache.allow_refresh().await;
    assert_eq!(finish(cache.refresh(&pool, Some(third.token), None).unwrap()).await, Some(Route::Delta));
    let fourth = cache.settled().await;
    drop(third);
    assert_eq!(fourth.token.0, revision(&pool).await);
    println!("HOME_MATRAS_PUBLICATION_CASE failed_capture_cooldown_recovery");

    // A refresh belongs to its detached task, not the initiating caller.
    let rows = cache.probe(&pool, None).await.unwrap().unwrap();
    let d = rows[0].get::<i64, _>("book_id");
    hold(&pool, d).await;
    let checkout = blocked.acquire().await.unwrap();
    cache.allow_refresh().await;
    let requester_cache = cache.clone();
    let requester_pool = blocked.clone();
    let observed = fourth.token;
    let (started_tx, started_rx) = oneshot::channel();
    let requester = tokio::spawn(async move {
        let handle = requester_cache.refresh(&requester_pool, Some(observed), None).unwrap();
        started_tx.send(()).unwrap();
        // Aborting this task drops the JoinHandle, not the refresh task.
        let _ = handle.await;
    });
    started_rx.await.unwrap();
    assert!(cache.gate.try_lock().is_err());
    requester.abort();
    assert!(requester.await.unwrap_err().is_cancelled());
    assert!(cache.gate.try_lock().is_err());
    drop(checkout);
    let fifth = cache.settled().await;
    assert_eq!(fifth.token.0, fourth.token.0 + 1);
    assert_eq!(fifth.token.0, revision(&pool).await);
    drop(fourth);
    println!("HOME_MATRAS_PUBLICATION_CASE cancelled_caller_detached_refresh");

    // Barrier recovery exercises real full replacement without allowing an
    // old Arc to force unbounded simultaneous generations.
    edit(&pool, "UPDATE books SET created_at=created_at+interval '1 second'
        WHERE id BETWEEN 24001 AND 25025").await;
    cache.allow_refresh().await;
    assert_eq!(finish(cache.refresh(&pool, Some(fifth.token), None).unwrap()).await, Some(Route::Barrier));
    let sixth = cache.settled().await;
    assert_eq!(sixth.token.0, revision(&pool).await);
    assert!(Arc::ptr_eq(&cache.slot.lock().await.retired.upgrade().unwrap(), &fifth));
    assert_ne!(fifth.token.0, sixth.token.0);
    let mut seen = HashSet::new();
    let retained_pair = fifth.index.bytes(&mut seen) + sixth.index.bytes(&mut seen);
    assert!(retained_pair <= 2 * EXISTING_BYTES);
    cache.allow_refresh().await;
    assert!(cache.refresh(&pool, Some(sixth.token), None).is_none());
    drop(fifth);
    oracle(&pool, &sixth, &member, &[a, b, c, d]).await;
    println!("HOME_MATRAS_PUBLICATION_CASE full_barrier_recovery pair_bytes={retained_pair}");

    // Session revocation remains a live decision even when the source
    // revision is unchanged and the same generation stays published.
    assert!(!cache.probe(&pool, Some(&member)).await.unwrap().unwrap().is_empty());
    let rev = revision(&pool).await;
    sqlx::query("UPDATE sessions SET revoked_at=now() WHERE user_id=$1")
        .bind(id).execute(&pool).await.unwrap();
    assert_eq!(revision(&pool).await, rev);
    assert!(cache.probe(&pool, Some(&member)).await.unwrap().unwrap().is_empty());
    assert!(Arc::ptr_eq(&sixth, &cache.settled().await));
    assert!(cache.slot.lock().await.retired.upgrade().is_none());
    println!("HOME_MATRAS_PUBLICATION_CASE live_session_revocation");
    println!("HOME_MATRAS_PUBLICATION_OK books={n} revision={rev} logical_bytes={}", sixth.index.logical_bytes());
    blocked.close().await;
    pool.close().await;
}
