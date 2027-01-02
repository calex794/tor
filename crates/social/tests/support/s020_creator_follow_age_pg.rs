//! S020/E-05: creator follows do not bypass live Book age rights.
//! Run only against the disposable tor_ci PostgreSQL database.
use sqlx::PgPool;
use tor_social::services::follow::{CreatorFollowError, PgCreatorFollows};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn e_05_s020_creator_source_book_age_revocation() {
    let url = std::env::var("TEST_DATABASE_URL").expect("disposable PG URL");
    assert!(url.ends_with("/tor_ci"), "production database forbidden");
    let pool = PgPool::connect(&url).await.unwrap();
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let author: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES($1,'E05 author','$argon2id$fixture') RETURNING id",
    )
    .bind(format!("e05-author-{nonce}@example.invalid"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let reader: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES($1,'E05 reader','$argon2id$fixture') RETURNING id",
    )
    .bind(format!("e05-reader-{nonce}@example.invalid"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let book: i64 = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
         VALUES($1,'ru','E05 age protected source','public',$2,'basic') RETURNING id",
    )
    .bind(format!("ci:e05:s020:{nonce}"))
    .bind(author)
    .fetch_one(&pool)
    .await
    .unwrap();

    let follows = PgCreatorFollows::new(pool.clone());
    assert_eq!(follows.follow_from_book(reader, book).await, Ok(author));
    let original = follows.list_active(reader, None).await.unwrap();
    assert_eq!(original.len(), 1);
    assert_eq!(
        original[0]
            .source_book
            .as_ref()
            .map(|(_, title)| title.as_str()),
        Some("E05 age protected source"),
    );
    let period = original[0].period_id;

    sqlx::query("UPDATE books SET access_level='adult' WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        follows.follow_from_book(reader, book).await,
        Err(CreatorFollowError::NotFound),
    );
    let denied = follows.list_active(reader, None).await.unwrap();
    assert_eq!(denied.len(), 1, "existing follow must be retained");
    assert_eq!(denied[0].period_id, period);
    assert_eq!(denied[0].source_book, None, "revocation hides title");

    sqlx::query("UPDATE users SET adult_enabled=TRUE WHERE id=$1")
        .bind(reader)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(follows.follow_from_book(reader, book).await, Ok(author));
    assert!(follows.list_active(reader, None).await.unwrap()[0]
        .source_book
        .is_some());

    sqlx::query("UPDATE books SET access_level='pro_adult' WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        follows.follow_from_book(reader, book).await,
        Err(CreatorFollowError::NotFound),
    );
    assert!(follows.list_active(reader, None).await.unwrap()[0]
        .source_book
        .is_none());
    sqlx::query(
        "INSERT INTO user_level_grants(user_id,level,source,is_active)
         VALUES($1,'pro_adult','moderation',TRUE)
         ON CONFLICT(user_id,level) DO UPDATE SET is_active=TRUE",
    )
    .bind(reader)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE users SET adult_enabled=FALSE WHERE id=$1")
        .bind(reader)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(follows.follow_from_book(reader, book).await, Ok(author));
    assert!(follows.list_active(reader, None).await.unwrap()[0]
        .source_book
        .is_some());

    sqlx::query(
        "UPDATE user_level_grants SET is_active=FALSE
         WHERE user_id=$1 AND level='pro_adult'",
    )
    .bind(reader)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        follows.follow_from_book(reader, book).await,
        Err(CreatorFollowError::NotFound),
    );
    assert!(follows.list_active(reader, None).await.unwrap()[0]
        .source_book
        .is_none());
    sqlx::query("UPDATE books SET access_level=NULL WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        follows.follow_from_book(reader, book).await,
        Err(CreatorFollowError::NotFound),
    );
    assert_eq!(
        follows.list_active(reader, None).await.unwrap()[0].source_book,
        None,
        "legacy NULL cannot become basic",
    );
    // A site administrator keeps independent access even without an age grant.
    sqlx::query(
        "INSERT INTO account_roles(user_id,role,is_active)
         VALUES($1,'administrator',TRUE)",
    )
    .bind(reader)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(follows.follow_from_book(reader, book).await, Ok(author));
    assert!(follows.list_active(reader, None).await.unwrap()[0]
        .source_book
        .is_some());
    sqlx::query("UPDATE account_roles SET is_active=FALSE WHERE user_id=$1")
        .bind(reader)
        .execute(&pool)
        .await
        .unwrap();
    assert!(follows.list_active(reader, None).await.unwrap()[0]
        .source_book
        .is_none());

    // Pending-deletion books remain privately accessible through the correct
    // reader path, but their old source title is no longer a public listing.
    sqlx::query(
        "UPDATE books SET access_level='basic',lifecycle_status='pending_deletion' WHERE id=$1",
    )
    .bind(book)
    .execute(&pool)
    .await
    .unwrap();
    assert!(follows.list_active(reader, None).await.unwrap()[0]
        .source_book
        .is_none());
    sqlx::query("UPDATE books SET lifecycle_status='in_progress' WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    assert!(follows.list_active(reader, None).await.unwrap()[0]
        .source_book
        .is_some());

    sqlx::query("UPDATE users SET account_state='suspended' WHERE id=$1")
        .bind(reader)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        follows.follow_from_book(reader, book).await,
        Err(CreatorFollowError::Invalid),
    );
    assert!(follows.list_active(reader, None).await.unwrap().is_empty());
    assert_eq!(follows.unfollow(reader, author).await, Ok(()));
    assert!(follows.list_active(reader, None).await.unwrap().is_empty());
    // No permanent migration or explicit deletion of immutable financial history.
}


#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn e_05_subscriber_loyalty_restores_active_time_without_counting_gaps() {
    let url = std::env::var("TEST_DATABASE_URL").expect("disposable PG URL");
    assert!(url.ends_with("/tor_ci"), "production database forbidden");
    let pool = PgPool::connect(&url).await.unwrap();
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut ids = Vec::new();
    for role in ["author", "reader"] {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO users(email_normalized,display_name,password_hash)
             VALUES($1,'Loyalty fixture','$argon2id$fixture') RETURNING id",
        )
        .bind(format!("loyalty-{role}-{nonce}@example.invalid"))
        .fetch_one(&pool)
        .await
        .unwrap();
        ids.push(id);
    }
    let (author, reader) = (ids[0], ids[1]);
    let follows = PgCreatorFollows::new(pool.clone());
    assert_eq!(follows.loyalty_state(reader, author).await.unwrap(), None);
    assert_eq!(follows.follow_profile(reader, author).await, Ok(author));
    let initial = follows.loyalty_state(reader, author).await.unwrap().unwrap();
    assert!(initial.active);
    let root = initial.loyalty_root_period_id;

    // Fixture clock only; production never accepts a caller's timestamp.
    sqlx::query(
        "UPDATE creator_follow_periods SET started_at=clock_timestamp()-interval '2160 hours'
         WHERE id=$1",
    )
    .bind(root)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(follows.unfollow(reader, author).await, Ok(()));
    let frozen = follows.loyalty_state(reader, author).await.unwrap().unwrap();
    assert!(!frozen.active);
    assert!(frozen.active_seconds >= 90 * 86400);
    assert!(!follows.is_following(reader, author).await.unwrap());
    assert!(follows.list_active(reader, None).await.unwrap().is_empty());

    // Move the entire closed interval back, keeping its exact duration.
    sqlx::query(
        "UPDATE creator_follow_periods
         SET started_at=started_at-interval '12 hours',ended_at=ended_at-interval '12 hours'
         WHERE id=$1",
    )
    .bind(root)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(follows.unfollow(reader, author).await, Ok(()));
    let paused = follows.loyalty_state(reader, author).await.unwrap().unwrap();
    assert_eq!(paused.active_seconds, frozen.active_seconds);
    assert!(paused.restore_seconds_remaining.unwrap() <= 43200);

    let (a, b) = tokio::join!(
        follows.follow_profile(reader, author),
        follows.follow_profile(reader, author)
    );
    assert_eq!(a, Ok(author));
    assert_eq!(b, Ok(author));
    let active = follows.loyalty_state(reader, author).await.unwrap().unwrap();
    assert!(active.active);
    assert_eq!(active.loyalty_root_period_id, root);
    assert_eq!(active.restore_seconds_remaining, None);
    let (id, carried, expected): (i64, i64, i64) = sqlx::query_as(
        "SELECT a.id,a.prior_active_microseconds,
                (EXTRACT(EPOCH FROM (p.ended_at-p.started_at))*1000000)::bigint
         FROM creator_follow_periods a JOIN creator_follow_periods p ON p.id=$3
         WHERE a.follower_user_id=$1 AND a.creator_user_id=$2 AND a.ended_at IS NULL",
    )
    .bind(reader)
    .bind(author)
    .bind(root)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_ne!(id, root);
    assert_eq!(carried, expected);
    let periods: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM creator_follow_periods WHERE follower_user_id=$1 AND creator_user_id=$2",
    )
    .bind(reader)
    .bind(author)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(periods, 2, "concurrent restores must create only one period");

    // A second restore keeps the same chain and adds precisely the latest
    // closed interval, never the gap or all prior periods a second time.
    follows.unfollow(reader, author).await.unwrap();
    follows.follow_profile(reader, author).await.unwrap();
    let (third, accumulated, preceding): (i64, i64, i64) = sqlx::query_as(
        "SELECT a.id,a.prior_active_microseconds,
                p.prior_active_microseconds +
                   (EXTRACT(EPOCH FROM (p.ended_at-p.started_at))*1000000)::bigint
         FROM creator_follow_periods a JOIN creator_follow_periods p ON p.id=$3
         WHERE a.follower_user_id=$1 AND a.creator_user_id=$2 AND a.ended_at IS NULL",
    )
    .bind(reader)
    .bind(author)
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(accumulated, preceding);
    assert_eq!(
        follows.loyalty_state(reader, author).await.unwrap().unwrap().loyalty_root_period_id,
        root
    );

    follows.unfollow(reader, author).await.unwrap();
    sqlx::query(
        "UPDATE creator_follow_periods
         SET started_at=started_at-interval '25 hours',ended_at=ended_at-interval '25 hours'
         WHERE id=$1",
    )
    .bind(third)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(follows.loyalty_state(reader, author).await.unwrap(), None);
    follows.follow_profile(reader, author).await.unwrap();
    let restarted = follows.loyalty_state(reader, author).await.unwrap().unwrap();
    assert!(restarted.active);
    assert_ne!(restarted.loyalty_root_period_id, root);
    let reset: i64 = sqlx::query_scalar(
        "SELECT prior_active_microseconds FROM creator_follow_periods WHERE id=$1",
    )
    .bind(restarted.loyalty_root_period_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(reset, 0);
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn e_05_subscriber_loyalty_exact_grace_boundary() {
    let url = std::env::var("TEST_DATABASE_URL").expect("disposable PG URL");
    assert!(url.ends_with("/tor_ci"), "production database forbidden");
    let pool = PgPool::connect(&url).await.unwrap();
    let results: (bool, bool, bool, bool) = sqlx::query_as(
        "SELECT
           tor_creator_follow_can_restore(t,t+interval '23 hours 59 minutes 59 seconds'),
           tor_creator_follow_can_restore(t,t+interval '23 hours 59 minutes 59.999999 seconds'),
           tor_creator_follow_can_restore(t,t+interval '24 hours'),
           tor_creator_follow_can_restore(t,t-interval '1 microsecond')
         FROM (SELECT '2027-01-01 00:00:00+00'::timestamptz AS t) fixture",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(results, (true, true, false, false));
}
