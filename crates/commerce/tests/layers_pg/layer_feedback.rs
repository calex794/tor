//! D2-02: isolated package feedback, no payment or reader-grant mutation.
use super::*;
use tor_commerce::repositories::layer_feedback::{FeedbackError, PgLayerFeedback};

async fn session(pool: &PgPool, user: i64, marker: u8) -> [u8; 32] {
    let digest = [marker; 32];
    sqlx::query(
        "INSERT INTO sessions(token_hash,user_id,expires_at)
         VALUES($1,$2,now()+INTERVAL '1 day')",
    )
    .bind(digest.as_slice())
    .bind(user)
    .execute(pool)
    .await
    .unwrap();
    digest
}

fn key(letter: char) -> String {
    format!("{}8", letter.to_string().repeat(42))
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn d_05_layer_feedback_has_own_rating_replay_cap_and_moderation() {
    let (pool, repo, owner, reader, book) = setup("layer-feedback").await;
    let (layer, _, _) = offer(&repo, owner, book, 250, false).await;
    let outsider: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES('d05-feedback-outsider@example.test','Outside','$argon2id$ci') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let owner_token = session(&pool, owner, 211).await;
    let reader_token = session(&pool, reader, 212).await;
    let other_token = session(&pool, outsider, 213).await;
    let feedback = PgLayerFeedback::new(pool.clone());
    let initial = feedback.read_public(layer, None).await.unwrap();
    assert_eq!(initial.rating_count, 0);
    assert_eq!(initial.average_rating, None);
    assert!(!initial.can_post);
    assert!(
        feedback
            .public_basic_summaries(&[layer])
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        feedback.public_basic_summaries(&[layer; 13]).await,
        Err(FeedbackError::Invalid)
    );

    assert_eq!(
        feedback.save_rating(reader, &other_token, layer, 5).await,
        Err(FeedbackError::NotFound)
    );
    assert_eq!(
        feedback.save_rating(reader, &reader_token, layer, 6).await,
        Err(FeedbackError::Invalid)
    );
    feedback
        .save_rating(reader, &reader_token, layer, 5)
        .await
        .unwrap();
    feedback
        .save_rating(reader, &reader_token, layer, 3)
        .await
        .unwrap();
    feedback
        .save_rating(outsider, &other_token, layer, 4)
        .await
        .unwrap();
    let rated = feedback
        .read_public(layer, Some(&reader_token))
        .await
        .unwrap();
    assert_eq!(rated.rating_count, 2);
    assert_eq!(rated.average_rating, Some(3.5));
    assert_eq!(rated.viewer_rating, Some(3));
    assert!(rated.can_post);
    let summaries = feedback
        .public_basic_summaries(&[layer, layer])
        .await
        .unwrap();
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[&layer].count, 2);
    assert_eq!(summaries[&layer].average, 3.5);
    assert_eq!(
        feedback
            .read_public(layer, None)
            .await
            .unwrap()
            .viewer_rating,
        None
    );

    let comment = feedback
        .add_comment(reader, &reader_token, layer, "  Review  ", &key('A'))
        .await
        .unwrap();
    assert_eq!(
        feedback
            .add_comment(reader, &reader_token, layer, "Review", &key('A'))
            .await,
        Ok(comment)
    );
    assert_eq!(
        feedback
            .add_comment(reader, &reader_token, layer, "Different", &key('A'))
            .await,
        Err(FeedbackError::Conflict)
    );
    let guest = feedback.read_public(layer, None).await.unwrap();
    assert_eq!(guest.comments.len(), 1);
    assert_eq!(guest.comments[0].body, "Review");
    assert!(!guest.comments[0].can_delete);
    assert_eq!(
        feedback
            .delete_comment(outsider, &other_token, layer, comment)
            .await,
        Err(FeedbackError::NotFound)
    );
    let own = feedback
        .read_public(layer, Some(&reader_token))
        .await
        .unwrap();
    assert!(own.comments[0].can_delete);
    feedback
        .delete_comment(owner, &owner_token, layer, comment)
        .await
        .unwrap();
    assert!(feedback
        .read_public(layer, None)
        .await
        .unwrap()
        .comments
        .is_empty());
    assert_eq!(
        feedback
            .add_comment(reader, &reader_token, layer, "Review", &key('A'))
            .await,
        Err(FeedbackError::Conflict)
    );
    for letter in ['B', 'C', 'D', 'E'] {
        feedback
            .add_comment(reader, &reader_token, layer, "Another", &key(letter))
            .await
            .unwrap();
    }
    assert_eq!(
        feedback
            .add_comment(reader, &reader_token, layer, "Too many", &key('F'))
            .await,
        Err(FeedbackError::RateLimited)
    );
    assert_eq!(
        feedback
            .add_comment(reader, &reader_token, layer, "Another", &key('B'))
            .await,
        Ok(feedback.read_public(layer, None).await.unwrap().comments[3].id)
    );
    let balance: i64 =
        sqlx::query_scalar("SELECT balance_minor FROM reader_wallet_accounts WHERE user_id=$1")
            .bind(reader)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(balance, 1500);
    let terms: i64 =
        sqlx::query_scalar("SELECT count(*)::bigint FROM commerce_layer_terms WHERE layer_id=$1")
            .bind(layer)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(terms, 0);
    let entries: i64 = sqlx::query_scalar(
        "SELECT count(*)::bigint FROM reader_wallet_entries
         WHERE user_id=$1 AND kind='layer_purchase'",
    )
    .bind(reader)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(entries, 0);
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn d_05_layer_feedback_requires_live_package_and_age_rights() {
    let (pool, repo, owner, reader, book) = setup("layer-feedback-age").await;
    let (layer, _, _) = offer(&repo, owner, book, 250, false).await;
    let token = session(&pool, reader, 214).await;
    let feedback = PgLayerFeedback::new(pool.clone());
    feedback
        .save_rating(reader, &token, layer, 4)
        .await
        .unwrap();
    sqlx::query("UPDATE commerce_layers SET status='hidden' WHERE id=$1")
        .bind(layer)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        feedback.read_public(layer, None).await,
        Err(FeedbackError::NotFound)
    );
    assert_eq!(
        feedback.save_rating(reader, &token, layer, 5).await,
        Err(FeedbackError::NotFound)
    );
    assert!(
        feedback
            .public_basic_summaries(&[layer])
            .await
            .unwrap()
            .is_empty()
    );
    sqlx::query("UPDATE commerce_layers SET status='active' WHERE id=$1")
        .bind(layer)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE books SET access_level='adult' WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        feedback.read_public(layer, None).await,
        Err(FeedbackError::NotFound)
    );
    assert_eq!(
        feedback.read_public(layer, Some(&token)).await,
        Err(FeedbackError::NotFound)
    );
    assert!(
        feedback
            .public_basic_summaries(&[layer])
            .await
            .unwrap()
            .is_empty()
    );
    sqlx::query("UPDATE users SET adult_enabled=TRUE WHERE id=$1")
        .bind(reader)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        feedback
            .read_public(layer, Some(&token))
            .await
            .unwrap()
            .viewer_rating,
        Some(4)
    );
    sqlx::query("UPDATE books SET access_level='pro_adult' WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        feedback.save_rating(reader, &token, layer, 5).await,
        Err(FeedbackError::NotFound)
    );
    sqlx::query(
        "INSERT INTO user_level_grants(user_id,level,source,is_active)
         VALUES($1,'pro_adult','moderation',TRUE)",
    )
    .bind(reader)
    .execute(&pool)
    .await
    .unwrap();
    feedback
        .save_rating(reader, &token, layer, 5)
        .await
        .unwrap();
    sqlx::query("UPDATE user_level_grants SET is_active=FALSE WHERE user_id=$1")
        .bind(reader)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        feedback.read_public(layer, Some(&token)).await,
        Err(FeedbackError::NotFound)
    );
    sqlx::query("UPDATE books SET access_level='basic' WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE sessions SET revoked_at=now() WHERE token_hash=$1")
        .bind(token.as_slice())
        .execute(&pool)
        .await
        .unwrap();
    let guest = feedback.read_public(layer, Some(&token)).await.unwrap();
    assert!(!guest.can_post);
    assert_eq!(guest.viewer_rating, None);
    assert_eq!(
        feedback
            .add_comment(reader, &token, layer, "Denied", &key('A'))
            .await,
        Err(FeedbackError::NotFound)
    );
    pool.close().await;
}
