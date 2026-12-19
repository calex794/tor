//! Current-schema catalogue, explicit preferences and live ACL behind retirement fences.
use sqlx::{postgres::PgPoolOptions, PgPool};
use std::time::Duration;
use tor_recommendations::{
    domain::feedback::{Choice, FeedbackError},
    repositories::PgRecommendations,
    services::feedback::new_ticket,
};

#[path = "support/current_analytics.rs"]
mod current_analytics;
#[path = "catalog_feed_pg/fixtures.rs"]
mod fixtures;
use fixtures::*;
#[path = "catalog_feed_pg/contextual.rs"]
mod contextual;

async fn fixture(name: &str) -> Fixture {
    let url = current_analytics::url("TEST_DATABASE_URL", "tor_app");
    let pool = PgPool::connect(&url).await.unwrap();
    current_analytics::assert_schema(&pool).await;
    Fixture::new(name, pool).await
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn explicit_hides_are_actor_local_and_catalogue_gets_are_read_only() {
    let f = fixture("preferences").await;
    let actor = f.actors[0];
    let book = f.books[4];
    let key = new_ticket().unwrap();
    f.store
        .set_feedback(actor, book, Choice::NotInterested, 0, &key)
        .await
        .unwrap();
    let state: (String, String) = sqlx::query_as(
        "SELECT p.expires_at::text,c.created_at::text
         FROM rec_book_preferences p JOIN rec_user_preference_commands c
           ON c.user_id=p.user_id AND c.command_type='feedback'
         WHERE p.user_id=$1 AND p.book_id=$2",
    )
    .bind(actor)
    .bind(book)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    let read_pool = PgPoolOptions::new()
        .max_connections(2)
        .after_connect(|connection, _| {
            Box::pin(async move {
                sqlx::query("SET default_transaction_read_only=on")
                    .execute(connection)
                    .await?;
                Ok(())
            })
        })
        .connect(&current_analytics::url("TEST_DATABASE_URL", "tor_app"))
        .await
        .unwrap();
    let reader = PgRecommendations::new(read_pool.clone());
    let hidden = reader.feed(Some(actor), Some(f.books[0]), 3).await.unwrap();
    assert_catalog(&hidden);
    assert!(!ids(&hidden).contains(&book));
    for viewer in [None, Some(f.actors[1])] {
        let other = reader.feed(viewer, Some(f.books[0]), 3).await.unwrap();
        assert_eq!(ids(&other)[0], book);
        assert_catalog(&other);
    }
    let unchanged: (String, String) = sqlx::query_as(
        "SELECT p.expires_at::text,c.created_at::text
         FROM rec_book_preferences p JOIN rec_user_preference_commands c
           ON c.user_id=p.user_id AND c.command_type='feedback'
         WHERE p.user_id=$1 AND p.book_id=$2",
    )
    .bind(actor)
    .bind(book)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(unchanged, state);
    let untouched: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM rec_subjects WHERE user_id=ANY($1::bigint[])),
                (SELECT count(*) FROM rec_preference_accounts WHERE user_id=$2)",
    )
    .bind(f.actors.as_slice())
    .bind(f.actors[1])
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(untouched, (0, 0));
    f.store
        .set_feedback(actor, book, Choice::Clear, 1, &new_ticket().unwrap())
        .await
        .unwrap();
    f.store
        .set_feedback(actor, book, Choice::NotInterested, 0, &key)
        .await
        .unwrap();
    let restored = reader.feed(Some(actor), Some(f.books[0]), 3).await.unwrap();
    assert_eq!(ids(&restored)[0], book);
    assert_eq!(restored.items[0].feedback_revision, Some(2));
    read_pool.close().await;
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn catalog_checks_live_book_account_and_age_rights_before_limit() {
    let f = fixture("rights").await;
    let actor = f.actors[0];
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(f.books[2])
        .execute(&f.pool)
        .await
        .unwrap();
    for (book, tier) in [(f.books[3], "adult"), (f.books[4], "pro_adult")] {
        sqlx::query("UPDATE books SET access_level=$2 WHERE id=$1")
            .bind(book)
            .bind(tier)
            .execute(&f.pool)
            .await
            .unwrap();
    }
    for viewer in [None, Some(actor)] {
        let basic = f.store.feed(viewer, Some(f.books[0]), 1).await.unwrap();
        assert_eq!(ids(&basic), vec![f.books[1]]);
        for restricted in &f.books[2..] {
            assert_eq!(
                f.store.feed(viewer, Some(*restricted), 20).await.err(),
                Some(FeedbackError::NotFound)
            );
        }
    }
    sqlx::query("UPDATE users SET adult_enabled=true WHERE id=$1")
        .bind(actor)
        .execute(&f.pool)
        .await
        .unwrap();
    assert_eq!(
        ids(&f
            .store
            .feed(Some(actor), Some(f.books[0]), 1)
            .await
            .unwrap()),
        vec![f.books[3]]
    );
    sqlx::query(
        "INSERT INTO user_level_grants(user_id,level,source,is_active)
         VALUES($1,'pro_adult','moderation',true)",
    )
    .bind(actor)
    .execute(&f.pool)
    .await
    .unwrap();
    assert_eq!(
        ids(&f
            .store
            .feed(Some(actor), Some(f.books[0]), 1)
            .await
            .unwrap()),
        vec![f.books[4]]
    );
    sqlx::query("UPDATE users SET account_state='suspended' WHERE id=$1")
        .bind(actor)
        .execute(&f.pool)
        .await
        .unwrap();
    assert!(f
        .store
        .feed(Some(actor), None, 20)
        .await
        .unwrap()
        .items
        .is_empty());
    assert_eq!(
        f.store.feed(Some(actor), Some(f.books[0]), 20).await.err(),
        Some(FeedbackError::NotFound)
    );
    sqlx::query("UPDATE books SET visibility_status='hidden' WHERE id=$1")
        .bind(f.books[0])
        .execute(&f.pool)
        .await
        .unwrap();
    assert_eq!(
        f.store.feed(None, Some(f.books[0]), 20).await.err(),
        Some(FeedbackError::NotFound)
    );
    for (viewer, seed, limit) in [
        (None, None, 0),
        (None, None, 21),
        (Some(0), None, 1),
        (None, Some(0), 1),
    ] {
        assert_eq!(
            f.store.feed(viewer, seed, limit).await.err(),
            Some(FeedbackError::Invalid)
        );
    }
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn catalog_does_not_wait_for_legacy_history_generation_or_rollout_tables() {
    let f = fixture("locked").await;
    let mut legacy = f.pool.begin().await.unwrap();
    sqlx::query(
        "LOCK TABLE rec_subjects,rec_reader_signals,rec_generations,
         rec_candidate_edges,rec_runtime_policy IN ACCESS EXCLUSIVE MODE",
    )
    .execute(&mut *legacy)
    .await
    .unwrap();
    let result = tokio::time::timeout(
        Duration::from_secs(2),
        f.store.feed(Some(f.actors[0]), Some(f.books[0]), 3),
    )
    .await;
    // A locked optional policy must not turn a missing seed into a public feed.
    let denied = tokio::time::timeout(
        Duration::from_secs(2),
        f.store.feed(None, Some(i64::MAX), 3),
    )
    .await;
    legacy.rollback().await.unwrap();
    assert_eq!(denied.unwrap().err(), Some(FeedbackError::NotFound));
    let feed = result
        .expect("catalogue GET must not depend on legacy analytics locks")
        .unwrap();
    assert_catalog(&feed);
    assert_eq!(ids(&feed), vec![f.books[4], f.books[3], f.books[2]]);
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn home_feed_excludes_reserved_books_before_limit_and_preserves_hide() {
    let f = fixture("home-reservations").await;
    let actor = f.actors[0];
    f.store
        .set_feedback(
            actor,
            f.books[3],
            Choice::NotInterested,
            0,
            &new_ticket().unwrap(),
        )
        .await
        .unwrap();
    let occupied = [f.books[4]];
    let feed = f
        .store
        .home_feed_excluding(Some(actor), &occupied, 2)
        .await
        .unwrap();
    assert_catalog(&feed);
    assert_eq!(ids(&feed), vec![f.books[2], f.books[1]]);
    let guest = f
        .store
        .home_feed_excluding(None, &occupied, 2)
        .await
        .unwrap();
    assert_eq!(ids(&guest), vec![f.books[3], f.books[2]]);
    assert_eq!(
        f.store.home_feed_excluding(None, &[0], 2).await.err(),
        Some(FeedbackError::Invalid)
    );
    let full = [i64::MAX; tor_contracts::recommendation::MAX_HOME_RESERVATIONS];
    assert!(f.store.home_feed_excluding(None, &full, 2).await.is_ok());
    let over = [1; tor_contracts::recommendation::MAX_HOME_RESERVATIONS + 1];
    assert_eq!(
        f.store.home_feed_excluding(None, &over, 2).await.err(),
        Some(FeedbackError::Invalid)
    );
    f.cleanup().await;
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn exact_chapter_seed_preserves_public_metadata_view() {
    let f = fixture("chapter-seed").await;
    let book = f.books[0];
    let chapter: i64 = sqlx::query_scalar(
        "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
         VALUES($1,1,'Seed chapter','public','free',0) RETURNING id",
    )
    .bind(book)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    let version: i64 = sqlx::query_scalar(
        "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
         VALUES($1,1,'Seed chapter body') RETURNING id",
    )
    .bind(chapter)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(f.store.seed_for_chapter(chapter).await.unwrap(), None);
    sqlx::query("INSERT INTO chapter_publications(chapter_id,version_id) VALUES($1,$2)")
        .bind(chapter)
        .bind(version)
        .execute(&f.pool)
        .await
        .unwrap();
    for (book_hold, chapter_hold) in [(false, false), (true, false), (false, true), (false, false)]
    {
        sqlx::query("UPDATE books SET admin_hold=$2 WHERE id=$1")
            .bind(book)
            .bind(book_hold)
            .execute(&f.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE chapters SET admin_hold=$2 WHERE id=$1")
            .bind(chapter)
            .bind(chapter_hold)
            .execute(&f.pool)
            .await
            .unwrap();
        let oracle: Option<i64> =
            sqlx::query_scalar("SELECT book_id FROM rec_public_chapter_links WHERE chapter_id=$1")
                .bind(chapter)
                .fetch_optional(&f.pool)
                .await
                .unwrap();
        assert_eq!(oracle, (!book_hold && !chapter_hold).then_some(book));
        assert_eq!(f.store.seed_for_chapter(chapter).await.unwrap(), oracle);
    }
    assert_eq!(f.store.seed_for_chapter(i64::MAX).await.unwrap(), None);
    f.cleanup().await;
}

#[path = "catalog_feed_pg/contextual_scale.rs"]
mod contextual_scale;

#[path = "catalog_feed_pg/shelf.rs"]
mod shelf;

#[path = "catalog_feed_pg/share_policy.rs"]
mod share_policy;
