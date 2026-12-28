use super::*;

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn reader_interests_use_only_top_five_live_ranked_books_and_valid_session() {
    let (pool, store, actor, book) = fixture("ranked-interests").await;
    let digest: [u8; 32] = sha2::Sha256::digest(format!("interests:{actor}")).into();
    sqlx::query(
        "INSERT INTO sessions(token_hash,user_id,expires_at) VALUES($1,$2,now()+interval '1 hour')",
    )
    .bind(digest.as_slice())
    .bind(actor)
    .execute(&pool)
    .await
    .unwrap();
    assert!(store
        .reader_interests(actor, &digest)
        .await
        .unwrap()
        .genres()
        .is_empty());
    assert!(store.reader_interests(actor, &[0; 32]).await.is_err());
    sqlx::query("INSERT INTO user_book_ranking_head(user_id) VALUES($1)")
        .bind(actor)
        .execute(&pool)
        .await
        .unwrap();
    let mut ids = vec![book];
    sqlx::query(
        "UPDATE books SET genres=ARRAY['ranked-first'],tags=ARRAY['favorite-tag'] WHERE id=$1",
    )
    .bind(book)
    .execute(&pool)
    .await
    .unwrap();
    for index in 1..6 {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO books(source_identity,target_language,title,visibility,access_level,genres,tags)
             VALUES($1,'ru','Ranked interests fixture','public','basic',ARRAY[$2::text],ARRAY['favorite-tag'])
             ON CONFLICT(source_identity,target_language) DO UPDATE SET genres=EXCLUDED.genres,
                tags=EXCLUDED.tags,admin_hold=false,is_deleted=false,visibility='public',
                visibility_status='active',access_level='basic' RETURNING id",
        )
        .bind(format!("ci:ranked-interests:{index}"))
        .bind(format!("ranked-{index}"))
        .fetch_one(&pool)
        .await
        .unwrap();
        ids.push(id);
    }
    for (index, id) in ids.iter().enumerate() {
        sqlx::query("INSERT INTO user_book_rank(user_id,book_id,tier) VALUES($1,$2,$3)")
            .bind(actor)
            .bind(id)
            .bind(i64::try_from(index).unwrap())
            .execute(&pool)
            .await
            .unwrap();
    }
    let profile = store.reader_interests(actor, &digest).await.unwrap();
    assert_eq!(profile.genres().len(), 5);
    assert!(!profile.genres().contains(&"ranked-5".to_owned()));
    assert_eq!(profile.tags(), &["favorite-tag".to_owned()]);
    assert_eq!(profile.score(&[], &["favorite-tag".into()], &[]), 5);
    assert_eq!(profile.score(&["ranked-first".into()], &[], &[]), 1);
    assert_eq!(counts(&pool, actor).await, (0, 0, 0, 0));
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    let profile = store.reader_interests(actor, &digest).await.unwrap();
    assert!(!profile.genres().contains(&"ranked-first".to_owned()));
    assert!(profile.genres().contains(&"ranked-5".to_owned()));
    sqlx::query("UPDATE books SET admin_hold=false WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    store
        .set_feedback(
            actor,
            book,
            Choice::NotInterested,
            0,
            &new_ticket().unwrap(),
        )
        .await
        .unwrap();
    let profile = store.reader_interests(actor, &digest).await.unwrap();
    assert!(!profile.genres().contains(&"ranked-first".to_owned()));
    sqlx::query("UPDATE sessions SET revoked_at=now() WHERE token_hash=$1")
        .bind(digest.as_slice())
        .execute(&pool)
        .await
        .unwrap();
    assert!(store.reader_interests(actor, &digest).await.is_err());
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn explicit_topics_are_private_revisioned_and_feed_interests() {
    use tor_recommendations::domain::{
        feedback::FeedbackError, topic_preferences::TopicPreferences,
    };

    let (pool, store, actor, _) = fixture("explicit-topic-settings").await;
    let digest: [u8; 32] = sha2::Sha256::digest(format!("topics:{actor}")).into();
    sqlx::query(
        "INSERT INTO sessions(token_hash,user_id,expires_at) VALUES($1,$2,now()+interval '1 hour')",
    )
    .bind(digest.as_slice())
    .bind(actor)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        store.topic_preferences(actor, &digest).await.unwrap(),
        TopicPreferences::default()
    );
    let settings = TopicPreferences {
        preferred_genres: vec!["cultivation".into()],
        preferred_tags: vec!["system".into()],
        preferred_fandoms: vec!["Marvel".into()],
        excluded_tags: vec!["unwanted".into()],
        ..Default::default()
    };
    assert_eq!(
        store
            .save_topic_preferences(actor, &digest, settings.clone())
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        store.save_topic_preferences(actor, &digest, settings).await,
        Err(FeedbackError::Conflict)
    );
    let read = store.topic_preferences(actor, &digest).await.unwrap();
    assert_eq!(read.revision, 1);
    assert_eq!(read.excluded_tags, vec!["unwanted"]);
    let interests = store.reader_interests(actor, &digest).await.unwrap();
    assert!(interests.genres().contains(&"cultivation".to_owned()));
    assert!(interests.tags().contains(&"system".to_owned()));
    assert!(interests.fandoms().contains(&"Marvel".to_owned()));
    assert_eq!(
        interests.score(
            &["cultivation".into()],
            &["system".into()],
            &["Marvel".into()]
        ),
        24
    );
    assert_eq!(
        store.topic_preferences(actor, &[0; 32]).await,
        Err(FeedbackError::Forbidden)
    );
    sqlx::query("UPDATE sessions SET revoked_at=now() WHERE token_hash=$1")
        .bind(digest.as_slice())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store.save_topic_preferences(actor, &digest, read).await,
        Err(FeedbackError::Forbidden)
    );
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn explicit_owner_exclusion_applies_before_rec_limit_not_to_direct_seed() {
    use tor_recommendations::domain::topic_preferences::TopicPreferences;

    let (pool, store, actor, _) = fixture("owner-settings").await;
    let digest: [u8; 32] = sha2::Sha256::digest(format!("owner-settings:{actor}")).into();
    sqlx::query(
        "INSERT INTO sessions(token_hash,user_id,expires_at) VALUES($1,$2,now()+interval '1 hour')",
    )
    .bind(digest.as_slice())
    .bind(actor)
    .execute(&pool)
    .await
    .unwrap();
    // Fresh owner with immutable economics; retire the book rather than delete
    // owned accounting history when the disposable fixture is finished.
    let owner: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES(gen_random_uuid()::text||'@tor-ci.example','Excluded author','$argon2id$test')
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let blocked: i64 = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level,owner_user_id)
         VALUES('ci:owner-pref:'||gen_random_uuid()::text,'ru','Excluded owner book','public','basic',$1)
         RETURNING id",
    )
    .bind(owner)
    .fetch_one(&pool)
    .await
    .unwrap();
    let key = blocked.to_string();
    let before = store.feed(Some(actor), None, 20).await.unwrap();
    assert!(before.items.iter().any(|item| item.book_id == key));
    let settings = TopicPreferences {
        excluded_owner_ids: vec![owner],
        ..Default::default()
    };
    assert_eq!(
        store
            .save_topic_preferences(actor, &digest, settings)
            .await
            .unwrap(),
        1
    );
    let read = store.topic_preferences(actor, &digest).await.unwrap();
    assert_eq!(read.excluded_owner_ids, vec![owner]);
    let filtered = store.feed(Some(actor), None, 20).await.unwrap();
    assert!(filtered.items.iter().all(|item| item.book_id != key));
    let guest = store.feed(None, None, 20).await.unwrap();
    assert!(guest.items.iter().any(|item| item.book_id == key));
    assert!(store.feed(Some(actor), Some(blocked), 20).await.is_ok());
    assert_eq!(counts(&pool, actor).await, (0, 0, 0, 0));
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(blocked)
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn reader_interests_bound_bookmark_votes_and_do_not_double_count_ranked_books() {
    let (pool, store, actor, book) = fixture("bookmark-interests").await;
    let digest: [u8; 32] = sha2::Sha256::digest(format!("bookmarks:{actor}")).into();
    sqlx::query(
        "INSERT INTO sessions(token_hash,user_id,expires_at) VALUES($1,$2,now()+interval '1 hour')",
    )
    .bind(digest.as_slice())
    .bind(actor)
    .execute(&pool)
    .await
    .unwrap();
    let tag = "bookmark-interest".to_owned();
    sqlx::query("UPDATE books SET tags=ARRAY[$1::text] WHERE id=$2")
        .bind(&tag)
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO reader_library_items(user_id,book_id) VALUES($1,$2)")
        .bind(actor)
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    let profile = store.reader_interests(actor, &digest).await.unwrap();
    assert_eq!(profile.score(&[], std::slice::from_ref(&tag), &[]), 1);

    sqlx::query("INSERT INTO user_book_ranking_head(user_id) VALUES($1)")
        .bind(actor)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO user_book_rank(user_id,book_id,tier) VALUES($1,$2,0)")
        .bind(actor)
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    let profile = store.reader_interests(actor, &digest).await.unwrap();
    assert_eq!(profile.score(&[], std::slice::from_ref(&tag), &[]), 1);

    let saved: Vec<i64> = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level,tags)
         SELECT $1||g::text,'ru','Bookmark signal','public','basic',ARRAY[$2::text]
         FROM generate_series(1,3) g RETURNING id",
    )
    .bind(format!("ci:bookmark-interest:{actor}:"))
    .bind(&tag)
    .fetch_all(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO reader_library_items(user_id,book_id)
         SELECT $1,unnest($2::bigint[])",
    )
    .bind(actor)
    .bind(&saved)
    .execute(&pool)
    .await
    .unwrap();
    let profile = store.reader_interests(actor, &digest).await.unwrap();
    assert_eq!(profile.score(&[], std::slice::from_ref(&tag), &[]), 3);
    assert_eq!(counts(&pool, actor).await, (0, 0, 0, 0));
    assert!(store.reader_interests(actor, &[0; 32]).await.is_err());

    sqlx::query("UPDATE books SET admin_hold=true WHERE id=ANY($1)")
        .bind(&saved[1..])
        .execute(&pool)
        .await
        .unwrap();
    let profile = store.reader_interests(actor, &digest).await.unwrap();
    assert_eq!(profile.score(&[], std::slice::from_ref(&tag), &[]), 2);
    sqlx::query("DELETE FROM reader_library_items WHERE user_id=$1 AND book_id=$2")
        .bind(actor)
        .bind(saved[0])
        .execute(&pool)
        .await
        .unwrap();
    let profile = store.reader_interests(actor, &digest).await.unwrap();
    assert_eq!(profile.score(&[], std::slice::from_ref(&tag), &[]), 1);
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1 OR id=ANY($2)")
        .bind(book)
        .bind(&saved)
        .execute(&pool)
        .await
        .unwrap();
}
