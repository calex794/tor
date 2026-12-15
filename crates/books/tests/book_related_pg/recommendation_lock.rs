//! HOME epoch / recommendation policy lock-order regression on the installed schema.
use sqlx::{postgres::PgPoolOptions, PgPool};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tor_books::repositories::recommendation_policy::{
    PgRecommendationPolicy, RecommendationPolicyError,
};
use tor_contracts::auth::{Actor, SessionActor, UserId};

async fn revision(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT revision FROM home_rank_epoch WHERE singleton")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn recommendation_settings_fk_does_not_invert_home_epoch() {
    let url = std::env::var("TEST_DATABASE_URL").expect("disposable PostgreSQL required");
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("@127.0.0.1:5432/tor_ci"));
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&url)
        .await
        .unwrap();
    let identity: (String, String) =
        sqlx::query_as("SELECT current_database()::text,current_user::text")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(identity, ("tor_ci".into(), "tor_app".into()));
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let owner: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES($1,'HOME lock fixture','$argon2id$fixture') RETURNING id",
    )
    .bind(format!("home-policy-lock-{stamp}@example.invalid"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let actor = SessionActor {
        actor: Actor {
            user_id: UserId::new(owner).unwrap(),
        },
        author: true,
        moderator: false,
        administrator: false,
    };
    let mut books: Vec<i64> = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level,owner_user_id)
         SELECT $1||n::text,'ru','HOME policy lock fixture '||n::text,'public','basic',$2
         FROM generate_series(1,2) n RETURNING id",
    )
    .bind(format!("ci:home-policy-lock:{stamp}:"))
    .bind(owner)
    .fetch_all(&pool)
    .await
    .unwrap();
    books.sort_unstable();
    let (a, b) = (books[0], books[1]);
    let eligible: i64 =
        sqlx::query_scalar("SELECT count(*) FROM rec_public_books WHERE id=ANY($1::bigint[])")
            .bind(&books)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(eligible, 2);

    let before = revision(&pool).await;
    let mut first = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL lock_timeout='8s'")
        .execute(&mut *first)
        .await
        .unwrap();
    sqlx::query("SET LOCAL statement_timeout='10s'")
        .execute(&mut *first)
        .await
        .unwrap();
    let holder: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *first)
        .await
        .unwrap();
    // First writer is staged at the precise point of the old inversion:
    // source Book row locked, audience and epoch written, relation FK next.
    sqlx::query("SELECT id FROM books WHERE id=$1 FOR NO KEY UPDATE")
        .bind(a)
        .fetch_one(&mut *first)
        .await
        .unwrap();
    sqlx::query("INSERT INTO book_recommendation_audiences(book_id,audience,revision) VALUES($1,'general',1)")
        .bind(a)
        .execute(&mut *first)
        .await
        .unwrap();
    assert_eq!(revision(&pool).await, before);

    // One dedicated connection gives the real production command an
    // observable backend PID. No timing assumption about lock acquisition.
    let second_pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .unwrap();
    sqlx::query("SET lock_timeout='8s'")
        .execute(&second_pool)
        .await
        .unwrap();
    sqlx::query("SET statement_timeout='10s'")
        .execute(&second_pool)
        .await
        .unwrap();
    let waiter: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&second_pool)
        .await
        .unwrap();
    let repo = PgRecommendationPolicy::new(second_pool.clone());
    let command = tokio::spawn(async move {
        repo.update_recommendation_settings(actor, b, 0, "general", &[a])
            .await
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let blockers: Vec<i32> = sqlx::query_scalar("SELECT pg_blocking_pids($1)")
                .bind(waiter)
                .fetch_one(&pool)
                .await
                .unwrap();
            if blockers.contains(&holder) {
                break;
            }
            assert!(
                !command.is_finished(),
                "command must reach the actual epoch wait"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("second writer must wait for first writer's epoch");
    // CAS and Book mutation still serialize: the second writer really owns
    // a row lock which conflicts with a competing non-key update.
    let error = sqlx::query("SELECT id FROM books WHERE id=$1 FOR NO KEY UPDATE NOWAIT")
        .bind(b)
        .fetch_one(&pool)
        .await
        .unwrap_err();
    assert_eq!(
        error.as_database_error().and_then(|e| e.code()).as_deref(),
        Some("55P03")
    );

    // With the old FOR UPDATE in the production method, this FK closes the
    // cycle. Both commits must succeed, without retrying or dropping a write.
    sqlx::query("INSERT INTO book_recommendation_relations(book_id,related_book_id) VALUES($1,$2)")
        .bind(a)
        .bind(b)
        .execute(&mut *first)
        .await
        .unwrap();
    first.commit().await.unwrap();
    let result = tokio::time::timeout(Duration::from_secs(12), command)
        .await
        .expect("second writer commit deadline")
        .unwrap();
    assert_eq!(result, Ok(1));
    assert_eq!(revision(&pool).await, before + 2);
    let edges: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT book_id,related_book_id FROM book_recommendation_relations
         WHERE book_id=ANY($1::bigint[]) ORDER BY book_id",
    )
    .bind(&books)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(edges, vec![(a, b), (b, a)]);
    let journal: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT revision,book_id FROM home_rank_delta WHERE revision>$1 ORDER BY revision,book_id",
    )
    .bind(before)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(journal, vec![(before + 1, a), (before + 2, b)]);

    // Same-source compare-and-swap is not weakened by the narrower lock.
    let repo = PgRecommendationPolicy::new(pool.clone());
    let (left, right) = tokio::join!(
        repo.update_recommendation_settings(actor, b, 1, "adult", &[]),
        repo.update_recommendation_settings(actor, b, 1, "unreviewed", &[]),
    );
    assert!(
        (left == Ok(2) && right == Err(RecommendationPolicyError::Conflict))
            || (right == Ok(2) && left == Err(RecommendationPolicyError::Conflict))
    );
    let settings = repo.recommendation_settings(actor, b).await.unwrap();
    assert_eq!(settings.revision, 2);
    assert_eq!(
        settings.audience,
        if left.is_ok() { "adult" } else { "unreviewed" }
    );
    assert!(settings.related.is_empty());
    assert_eq!(revision(&pool).await, before + 3);
    sqlx::query("DELETE FROM book_recommendation_relations WHERE book_id=ANY($1::bigint[])")
        .bind(&books)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM book_recommendation_audiences WHERE book_id=ANY($1::bigint[])")
        .bind(&books)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=ANY($1::bigint[])")
        .bind(&books)
        .execute(&pool)
        .await
        .unwrap();
    second_pool.close().await;
    pool.close().await;
    println!("HOME_POLICY_FK_NO_KEY_UPDATE_AND_CAS_PASS");
}
