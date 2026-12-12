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
