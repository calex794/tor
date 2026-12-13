//! HOME-PERF-24b: actual recommendation repository and E1 lock ordering.
use sqlx::{postgres::PgPoolOptions, PgPool};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tor_books::repositories::recommendation_policy::PgRecommendationPolicy;
use tor_contracts::auth::{Actor, SessionActor, UserId};

async fn epoch(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT revision FROM home_rank_epoch WHERE singleton")
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn wait_block(pool: &PgPool, waiter: i32, holder: i32) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let blocked: bool = sqlx::query_scalar("SELECT $2=ANY(pg_blocking_pids($1))")
                .bind(waiter)
                .bind(holder)
                .fetch_one(pool)
                .await
                .unwrap();
            if blocked {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("repository must wait on the related Book FK");
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn recommendation_epoch_relation_locks_precede_audience_write() {
    let url = std::env::var("TEST_DATABASE_URL").expect("disposable PostgreSQL required");
    assert!(
        url.starts_with("postgresql://tor_app:") && url.ends_with("@127.0.0.1:5432/tor_ci")
    );
    let pool = PgPool::connect(&url).await.unwrap();
    let dedicated = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .unwrap();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let owner: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES($1,'Epoch relation fixture','$argon2id$fixture') RETURNING id",
    )
    .bind(format!("home-epoch-related-{stamp}@example.invalid"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let mut ids: Vec<i64> = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level,owner_user_id)
         SELECT $1||g::text,'ru','Epoch related book','public','basic',$2
         FROM generate_series(1,2) g RETURNING id",
    )
    .bind(format!("ci:home-epoch-related:{stamp}:"))
    .bind(owner)
    .fetch_all(&pool)
    .await
    .unwrap();
    ids.sort_unstable();
    let (a, b) = (ids[0], ids[1]);
    let actor = SessionActor {
        actor: Actor {
            user_id: UserId::new(owner).unwrap(),
        },
        author: true,
        moderator: false,
        administrator: false,
    };
    sqlx::query("SET statement_timeout='15s'")
        .execute(&dedicated)
        .await
        .unwrap();
    let waiter: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&dedicated)
        .await
        .unwrap();
    let before = epoch(&pool).await;

    let mut holder = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL statement_timeout='10s'")
        .execute(&mut *holder)
        .await
        .unwrap();
    let holder_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *holder)
        .await
        .unwrap();
    sqlx::query("SELECT id FROM books WHERE id=$1 FOR UPDATE")
        .bind(b)
        .fetch_one(&mut *holder)
        .await
        .unwrap();

    let repo = PgRecommendationPolicy::new(dedicated.clone());
    let pending = tokio::spawn(async move {
        repo.update_recommendation_settings(actor, a, 0, "general", &[b])
            .await
    });
    wait_block(&pool, waiter, holder_pid).await;

    // The real repository is blocked on B. Its epoch must not yet be held:
    // this write on B succeeds before A's FK can be released.
    sqlx::query(
        "INSERT INTO book_recommendation_audiences(book_id,audience,revision)
         VALUES($1,'general',1)",
    )
    .bind(b)
    .execute(&mut *holder)
    .await
    .expect("no E1/FK lock inversion");
    holder.commit().await.unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(15), pending)
            .await
            .expect("repository completion deadline")
            .unwrap(),
        Ok(1)
    );
    assert_eq!(epoch(&pool).await, before + 2);

    let repo = PgRecommendationPolicy::new(pool.clone());
    let stable = epoch(&pool).await;
    // Opposite source/target roles must remain compatible with FK KEY SHARE.
    let ab = [b];
    let ba = [a];
    let (left, right) = tokio::time::timeout(Duration::from_secs(15), async {
        tokio::join!(
            repo.update_recommendation_settings(actor, a, 1, "general", &ab),
            repo.update_recommendation_settings(actor, b, 1, "general", &ba)
        )
    })
    .await
    .expect("reciprocal settings update deadline");
    assert_eq!(left, Ok(2));
    assert_eq!(right, Ok(2));
    // Both UPSERTs only advance CAS revisions; no candidate invalidation.
    assert_eq!(epoch(&pool).await, stable);
    let first = repo.recommendation_settings(actor, a).await.unwrap();
    let second = repo.recommendation_settings(actor, b).await.unwrap();
    assert_eq!((first.revision, first.related), (2, vec![b]));
    assert_eq!((second.revision, second.related), (2, vec![a]));

    sqlx::query("UPDATE books SET admin_hold=true WHERE id=ANY($1::bigint[])")
        .bind(&ids)
        .execute(&pool)
        .await
        .unwrap();
    dedicated.close().await;
    pool.close().await;
    println!("HOME_RANK_E1_REAL_REPOSITORY_LOCK_ORDER_PASS");
}
