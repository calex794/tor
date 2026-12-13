//! Installed E1/M9b concurrency: commit visibility and actual epoch contention.
use super::*;

async fn tx_revision(tx: &mut Transaction<'_, Postgres>) -> i64 {
    sqlx::query_scalar("SELECT revision FROM home_rank_epoch WHERE singleton")
        .fetch_one(&mut **tx)
        .await
        .unwrap()
}

async fn pid(tx: &mut Transaction<'_, Postgres>) -> i32 {
    sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut **tx)
        .await
        .unwrap()
}

async fn wait_for_block(pool: &PgPool, waiter: i32, holder: i32) {
    // Observe the actual lock dependency, not an assumed scheduling delay.
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let blockers: Vec<i32> = sqlx::query_scalar("SELECT pg_blocking_pids($1)")
                .bind(waiter)
                .fetch_one(pool)
                .await
                .unwrap();
            if blockers.contains(&holder) {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("E1 writer did not wait for the epoch holder");
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn home_rank_pg_concurrent_epoch_and_snapshot() {
    let fixture = Fixture::new().await;
    let generation = snapshot::load(&fixture.pool).await.unwrap();
    let before = fixture.revision().await;

    let mut reader = fixture.pool.begin().await.unwrap();
    limits(&mut reader, true).await.unwrap();
    let old_rows = read_generation(&mut reader, &generation, None)
        .await
        .unwrap()
        .expect("old generation must match the pinned reader");
    let book = old_rows
        .iter()
        .map(|r| r.get::<i64, _>("book_id"))
        .find(|id| fixture.ids.binary_search(id).is_ok())
        .expect("reader must include a fixture book");
    assert_eq!(tx_revision(&mut reader).await, before);

    let mut writer = fixture.pool.begin().await.unwrap();
    sqlx::query("SET LOCAL statement_timeout='10s'")
        .execute(&mut *writer)
        .await
        .unwrap();
    let holder = pid(&mut writer).await;
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(book)
        .execute(&mut *writer)
        .await
        .unwrap();
    assert_eq!(tx_revision(&mut writer).await, before + 1);
    // A separate READ COMMITTED observer cannot see uncommitted invalidation.
    assert_eq!(fixture.revision().await, before);

    // Non-candidate metadata on a disjoint book must not wait on the epoch.
    let metadata_book = *fixture
        .ids
        .iter()
        .rev()
        .find(|&&id| id != book)
        .unwrap();
    let mut metadata = fixture.pool.begin().await.unwrap();
    limits(&mut metadata, false).await.unwrap();
    sqlx::query("UPDATE books SET title='Concurrent live title' WHERE id=$1")
        .bind(metadata_book)
        .execute(&mut *metadata)
        .await
        .unwrap();
    metadata.commit().await.unwrap();
    assert_eq!(fixture.revision().await, before);

    // A different source table still shares the E1 epoch lock.
    let campaign: i64 = sqlx::query_scalar(
        "SELECT id FROM editorial_campaigns
         WHERE book_id=ANY($1::bigint[]) AND book_id<>$2
           AND slot='home_promo_strip' AND status='active'
         ORDER BY id LIMIT 1",
    )
    .bind(&fixture.ids)
    .bind(book)
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    let mut contender = fixture.pool.begin().await.unwrap();
    sqlx::query("SET LOCAL lock_timeout='5s'")
        .execute(&mut *contender)
        .await
        .unwrap();
    sqlx::query("SET LOCAL statement_timeout='8s'")
        .execute(&mut *contender)
        .await
        .unwrap();
    sqlx::query("SELECT set_config('tor.editorial_session',encode($1::bytea,'hex'),true)")
        .bind(fixture.admin.session_digest.as_slice())
        .execute(&mut *contender)
        .await
        .unwrap();
    let waiter = pid(&mut contender).await;
    let competing = tokio::spawn(async move {
        sqlx::query("UPDATE editorial_campaigns SET status='paused',revision=revision+1,updated_at=now() WHERE id=$1")
            .bind(campaign)
            .execute(&mut *contender)
            .await
            .unwrap();
        contender.commit().await.unwrap();
    });
    wait_for_block(&fixture.pool, waiter, holder).await;
    writer.commit().await.unwrap();
    tokio::time::timeout(Duration::from_secs(8), competing)
        .await
        .expect("campaign writer deadline")
        .unwrap();
    assert_eq!(fixture.revision().await, before + 2);

    // The pinned old transaction retains both its source and epoch snapshot.
    assert_eq!(tx_revision(&mut reader).await, before);
    let pinned = read_generation(&mut reader, &generation, None)
        .await
        .unwrap()
        .expect("pinned snapshot must remain internally consistent");
    assert!(pinned.iter().any(|r| r.get::<i64, _>("book_id") == book));
    reader.commit().await.unwrap();

    let mut fresh = fixture.pool.begin().await.unwrap();
    limits(&mut fresh, true).await.unwrap();
    assert!(read_generation(&mut fresh, &generation, None)
        .await
        .unwrap()
        .is_none());
    fresh.commit().await.unwrap();

    let rebuilt = snapshot::load(&fixture.pool).await.unwrap();
    let actual = parity(&fixture, &rebuilt, None).await;
    assert!(actual.iter().all(|r| r.0 != book && r.3 != Some(campaign)));

    // A relevant mutation rolled back must restore both the source and epoch.
    let stable = fixture.revision().await;
    let mut rollback = fixture.pool.begin().await.unwrap();
    sqlx::query("UPDATE books SET admin_hold=false WHERE id=$1")
        .bind(book)
        .execute(&mut *rollback)
        .await
        .unwrap();
    assert_eq!(tx_revision(&mut rollback).await, stable + 1);
    rollback.rollback().await.unwrap();
    assert_eq!(fixture.revision().await, stable);
    assert!(parity(&fixture, &rebuilt, None)
        .await
        .iter()
        .all(|r| r.0 != book));
    fixture.clean().await;
    println!("HOME_RANK_E1_CONCURRENT_SNAPSHOT_PASS");
}
