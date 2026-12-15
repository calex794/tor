//! Bounded grouped projection against the serial journal oracle.
//! Same logged schema, same admitted masks and synchronous commits.
use super::super::flow_next_storage::{wal_position, wal_since};
use super::*;
use std::io::Write;

const PAGES: i64 = 32;
const BATCHES: i64 = 8;

fn requested(batch: i64) -> Masks {
    let high = 1_u128 << 64;
    let bit = 1_u128 << u32::try_from(batch - 1).unwrap();
    // Some overlaps, sparse late views, and the 65th occurrence.
    [bit | 1, high | bit, 2 | (bit << 8)]
}

async fn seed(conn: &mut PgConnection, first: i64) {
    for page in first..first + PAGES {
        issue_page(conn, page, false).await;
        for batch in (1..=BATCHES).rev() {
            let masks = requested(batch);
            assert_eq!(
                append(conn, page, batch, masks, (1_u128 << 65) - 1).await,
                Ack::Stored(masks)
            );
        }
    }
}

async fn run(conn: &mut PgConnection, first: i64, width: i64) -> (u64, u128, i64) {
    let before = wal_position(conn).await;
    let start = std::time::Instant::now();
    let mut commits = 0;
    for page in first..first + PAGES {
        let mut applied = 0;
        while applied < usize::try_from(BATCHES).unwrap() {
            let mut tx = conn.begin().await.unwrap();
            let count = project_many(&mut tx, page, width).await;
            assert!(count > 0 && count <= usize::try_from(width).unwrap());
            tx.commit().await.unwrap();
            applied += count;
            commits += 1;
        }
        assert_eq!(applied, usize::try_from(BATCHES).unwrap());
    }
    let elapsed = start.elapsed().as_micros();
    let wal = wal_since(conn, &before).await;
    assert!(wal > 0);
    (commits, elapsed, wal)
}

pub(super) async fn compare(conn: &mut PgConnection) {
    let serial = 100;
    let grouped = 200;
    seed(conn, serial).await;
    seed(conn, grouped).await;

    // A grouped transaction is also all-or-nothing on rollback.
    let mut tx = conn.begin().await.unwrap();
    assert_eq!(project_many(&mut tx, grouped, BATCHES).await, 8);
    tx.rollback().await.unwrap();
    assert_eq!(counts(conn, grouped).await, (65, 0, 0, 0, 0));

    let a = run(conn, serial, 1).await;
    let b = run(conn, grouped, BATCHES).await;
    assert_eq!(a.0, 256);
    assert_eq!(b.0, 32);
    let differences: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM fn_count a FULL JOIN fn_count b
         ON b.page=a.page+100 AND a.slot=b.slot
         WHERE (a.page BETWEEN 100 AND 131 OR b.page BETWEEN 200 AND 231)
           AND (a.page IS NULL OR b.page IS NULL
             OR (a.opportunities,a.rendered,a.viewed,a.clicked,a.unseen)
             IS DISTINCT FROM
                (b.opportunities,b.rendered,b.viewed,b.clicked,b.unseen))",
    )
    .fetch_one(&mut *conn)
    .await
    .unwrap();
    assert_eq!(differences, 0);
    for page in serial..serial + PAGES {
        assert_eq!(counts(conn, page).await, (65, 17, 9, 9, 0));
        assert_eq!(counts(conn, page + 100).await, (65, 17, 9, 9, 0));
    }
    let pending: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM fn_batch WHERE page BETWEEN 100 AND 231 AND NOT applied",
    )
    .fetch_one(&mut *conn)
    .await
    .unwrap();
    assert_eq!(pending, 0);
    writeln!(
        std::io::stdout().lock(),
        "FLOW_NEXT_PROJECTION_OK pages_per_arm={PAGES} batches_per_arm=256 slots_per_arm=2080 serial_commits={} grouped_commits={} serial_us={} grouped_us={} serial_wal_delta_bytes={} grouped_wal_delta_bytes={}",
        a.0, b.0, a.1, b.1, a.2, b.2,
    )
    .unwrap();
}
