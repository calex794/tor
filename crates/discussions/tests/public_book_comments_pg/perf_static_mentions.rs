//! E-02/E-03: exercise batched handle resolution and mention insertion on PG.
use super::{CreateResult, PgPublicBookComments};
use std::time::{SystemTime, UNIX_EPOCH};
use tor_discussions::{domain::mentions::MentionKey, repositories::mentions::PgMentions};

#[tokio::test]
#[ignore = "requires isolated TEST_DATABASE_URL ending /tor_ci"]
async fn e_02_e03_mention_batch_preserves_order_limit_visibility_and_replay() {
    let url = std::env::var("TEST_DATABASE_URL").expect("disposable PG");
    assert!(url.ends_with("/tor_ci") && url.contains("127.0.0.1"));
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut users = Vec::new();
    let mut handles = Vec::new();
    for i in 0..9 {
        let handle = format!("perf_{nonce:x}_{i}");
        let user: i64 = sqlx::query_scalar(
            "INSERT INTO users(email_normalized,display_name,password_hash)
             VALUES($1,$2,'$argon2id$fixture') RETURNING id",
        )
        .bind(format!("{handle}@example.invalid"))
        .bind(&handle)
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO account_settings(user_id,handle) VALUES($1,$2)")
            .bind(user)
            .bind(&handle)
            .execute(&pool)
            .await
            .unwrap();
        users.push(user);
        handles.push(handle);
    }
    let book: i64 = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level)
         VALUES($1,'ru','Mention batch','public','basic') RETURNING id",
    )
    .bind(format!("ci:perf-static-05:{nonce}"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let store = PgPublicBookComments::new(pool.clone());
    // Six eligible participants, one hidden participant, one outsider.
    for user in &users[1..=7] {
        assert!(matches!(
            store
                .create(*user, book, "Participating", &"p".repeat(43), &[9; 32])
                .await,
            CreateResult::Created(_)
        ));
    }
    sqlx::query(
        "UPDATE discussion_comments SET visibility='hidden'
         WHERE book_id=$1 AND author_user_id=$2",
    )
    .bind(book)
    .bind(users[7])
    .execute(&pool)
    .await
    .unwrap();

    // Standalone E-03 resolver: input order, duplicate tokens, hidden and
    // foreign participants, and the original first-100-token bound.
    let resolver = PgMentions::new(pool.clone());
    let keys = vec![
        MentionKey::Handle(handles[2].clone()),
        MentionKey::User(users[1]),
        MentionKey::InvalidUserToken,
        MentionKey::Handle(handles[2].clone()),
        MentionKey::User(users[7]),
        MentionKey::Handle(handles[8].clone()),
        MentionKey::User(0),
        MentionKey::Handle("missing_mention".into()),
    ];
    assert_eq!(
        resolver.verified_candidates(book, &keys).await.unwrap(),
        vec![
            (keys[0].clone(), users[2]),
            (keys[1].clone(), users[1]),
            (keys[3].clone(), users[2]),
        ]
    );
    let mut limit = vec![MentionKey::InvalidUserToken; 99];
    limit.push(MentionKey::User(users[1]));
    limit.push(MentionKey::User(users[2]));
    assert_eq!(
        resolver.verified_candidates(book, &limit).await.unwrap(),
        vec![(MentionKey::User(users[1]), users[1])]
    );
    assert!(resolver
        .verified_candidates(book, &[])
        .await
        .unwrap()
        .is_empty());
    assert!(resolver
        .verified_candidates(i64::MAX, &keys)
        .await
        .unwrap()
        .is_empty());

    let body = format!(
        "@{} @{} @[user:{}] @{} @{} @{} @{} @{} @{} @{} @[user:{}] @[user:{}] ||@{}|| @missing_mention",
        handles[1].to_ascii_uppercase(),
        handles[1],
        users[1],
        handles[2],
        handles[3],
        handles[4],
        handles[5],
        handles[6],
        handles[7],
        handles[8],
        users[8],
        users[0],
        handles[6],
    );
    let expected = format!(
        "@[user:{}] @[user:{}] @[user:{}] @[user:{}] @[user:{}] @[user:{}] @[user:{}] @пользователь @{} @{} @пользователь @пользователь ||@{}|| @missing_mention",
        users[1],
        users[1],
        users[1],
        users[2],
        users[3],
        users[4],
        users[5],
        handles[7],
        handles[8],
        handles[6],
    );
    let key = "m".repeat(43);
    let hash = [10; 32];
    let id = match store.create(users[0], book, &body, &key, &hash).await {
        CreateResult::Created(id) => id,
        other => panic!("mention write: {other:?}"),
    };
    let saved: String = sqlx::query_scalar("SELECT body FROM discussion_comments WHERE id=$1")
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(saved, expected);
    let mut expected_recipients = users[1..=5].to_vec();
    expected_recipients.sort_unstable();
    let recipients: Vec<i64> = sqlx::query_scalar(
        "SELECT recipient_user_id FROM discussion_comment_mentions
         WHERE comment_id=$1 ORDER BY recipient_user_id",
    )
    .bind(id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(recipients, expected_recipients);

    // Replayed submissions retain their original canonical body and recipients
    // even when a formerly hidden participant becomes visible.
    sqlx::query(
        "UPDATE discussion_comments SET visibility='visible'
         WHERE book_id=$1 AND author_user_id=$2",
    )
    .bind(book)
    .bind(users[7])
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE discussion_comments SET visibility='hidden'
         WHERE book_id=$1 AND author_user_id=$2",
    )
    .bind(book)
    .bind(users[1])
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        store.create(users[0], book, &body, &key, &hash).await,
        CreateResult::Replayed(id)
    );
    let saved_again: String =
        sqlx::query_scalar("SELECT body FROM discussion_comments WHERE id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(saved_again, expected);
    let replayed: Vec<i64> = sqlx::query_scalar(
        "SELECT recipient_user_id FROM discussion_comment_mentions
         WHERE comment_id=$1 ORDER BY recipient_user_id",
    )
    .bind(id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(replayed, expected_recipients);

    let plain = match store
        .create(users[0], book, "No mentions", &"n".repeat(43), &[11; 32])
        .await
    {
        CreateResult::Created(id) => id,
        other => panic!("plain write: {other:?}"),
    };
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM discussion_comment_mentions WHERE comment_id=$1")
            .bind(plain)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 0);

    sqlx::query("DELETE FROM discussion_comments WHERE book_id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM books WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM users WHERE id=ANY($1)")
        .bind(&users)
        .execute(&pool)
        .await
        .unwrap();
}
