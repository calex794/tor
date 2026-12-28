use super::*;
use tor_recommendations::{
    domain::topic_preferences::TopicPreferences,
    repositories::exposure::{HomeDiscoveryObservation, HomeDiscoverySnapshot},
};

async fn candidate(pool: &PgPool, actor: i64, tag: &str) -> i64 {
    let book: i64 = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level,tags)
         VALUES('ci:underexposed:'||$1::bigint::text||':'||gen_random_uuid()::text,
                'ru','Underexposed fixture','public','basic',ARRAY[$2::text]) RETURNING id",
    )
    .bind(actor)
    .bind(tag)
    .fetch_one(pool)
    .await
    .unwrap();
    let chapter: i64 = sqlx::query_scalar(
        "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
         VALUES($1,1,'First','public','free',0) RETURNING id",
    )
    .bind(book)
    .fetch_one(pool)
    .await
    .unwrap();
    let version: i64 = sqlx::query_scalar(
        "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
         VALUES($1,1,'Fixture text') RETURNING id",
    )
    .bind(chapter)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO chapter_publications(chapter_id,version_id) VALUES($1,$2)")
        .bind(chapter)
        .bind(version)
        .execute(pool)
        .await
        .unwrap();
    book
}

async fn selected(
    store: &PgRecommendations,
    actor: i64,
    digest: &[u8; 32],
    snapshot: &HomeDiscoverySnapshot,
) -> Vec<i64> {
    store
        .home_underexposed_cards(actor, digest, snapshot)
        .await
        .unwrap()
        .into_iter()
        .map(|card| card.book_id)
        .collect()
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn underexposed_selection_requires_confirmed_evidence_and_live_weighted_relevance() {
    let (pool, store, actor, _) = fixture("underexposed-home").await;
    let digest: [u8; 32] = sha2::Sha256::digest(format!("underexposed:{actor}")).into();
    sqlx::query(
        "INSERT INTO sessions(token_hash,user_id,expires_at) VALUES($1,$2,now()+interval '1 hour')",
    )
    .bind(digest.as_slice())
    .bind(actor)
    .execute(&pool)
    .await
    .unwrap();
    let weak = candidate(&pool, actor, "weak-discovery").await;
    let strong = candidate(&pool, actor, "strong-discovery").await;
    let unknown = candidate(&pool, actor, "strong-discovery").await;
    let unrelated = candidate(&pool, actor, "unrelated-discovery").await;
    let observed = candidate(&pool, actor, "strong-discovery").await;
    let blocked = candidate(&pool, actor, "strong-discovery").await;
    sqlx::query("UPDATE books SET tags=ARRAY['strong-discovery','excluded-discovery'] WHERE id=$1")
        .bind(blocked)
        .execute(&pool)
        .await
        .unwrap();
    let (checked_at_epoch, until_epoch): (i64, i64) = sqlx::query_as(
        "SELECT floor(extract(epoch FROM now()))::bigint,
                floor((extract(epoch FROM now())-900)/3600)::bigint*3600",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let mut snapshot = HomeDiscoverySnapshot {
        checked_at_epoch,
        until_epoch,
        healthy: true,
        rows: [
            (weak, Some(0)),
            (unrelated, Some(0)),
            (unknown, None),
            (observed, Some(5)),
            (blocked, Some(1)),
            (strong, Some(4)),
        ]
        .into_iter()
        .map(|(book_id, observed_views)| HomeDiscoveryObservation {
            book_id,
            observed_views,
        })
        .collect(),
    };
    assert!(selected(&store, actor, &digest, &snapshot).await.is_empty());
    store
        .save_topic_preferences(
            actor,
            &digest,
            TopicPreferences {
                preferred_tags: vec!["strong-discovery".into()],
                excluded_tags: vec!["excluded-discovery".into()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    sqlx::query("INSERT INTO user_book_ranking_head(user_id) VALUES($1)")
        .bind(actor)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO user_book_rank(user_id,book_id,tier) VALUES($1,$2,0)")
        .bind(actor)
        .bind(weak)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        selected(&store, actor, &digest, &snapshot).await,
        vec![strong, weak]
    );
    // A strong supplied signal must never add an excluded or unqualified
    // participant, break a relevance tier or alter the served shelf.
    use tor_recommendations::repositories::feedback::ReturnSample;
    let high = Some(ReturnSample {
        returned: 20,
        eligible: 20,
    });
    let low = Some(ReturnSample {
        returned: 0,
        eligible: 20,
    });
    let signals = std::collections::BTreeMap::from([
        (strong, [low; 2]),
        (weak, [high; 2]),
        (unrelated, [high; 2]),
        (unknown, [high; 2]),
        (observed, [high; 2]),
        (blocked, [high; 2]),
    ]);
    let order = store
        .compare_discovery(actor, &digest, &snapshot, &signals)
        .await
        .unwrap();
    assert_eq!(
        order
            .iter()
            .map(|r| (r.book_id, r.baseline, r.shadow))
            .collect::<Vec<_>>(),
        [(strong, 1, 1), (weak, 2, 2)]
    );
    snapshot.healthy = false;
    assert!(selected(&store, actor, &digest, &snapshot).await.is_empty());
    snapshot.healthy = true;
    snapshot.checked_at_epoch -= 121;
    assert!(selected(&store, actor, &digest, &snapshot).await.is_empty());
    snapshot.checked_at_epoch = checked_at_epoch;
    let duplicate = snapshot.rows[0].clone();
    snapshot.rows.push(duplicate);
    assert_eq!(
        store
            .home_underexposed_cards(actor, &digest, &snapshot)
            .await,
        Err(FeedbackError::Invalid)
    );
    snapshot.rows.pop();

    store
        .set_feedback(
            actor,
            strong,
            Choice::NotInterested,
            0,
            &new_ticket().unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        selected(&store, actor, &digest, &snapshot).await,
        vec![weak]
    );
    let order = store
        .compare_discovery(actor, &digest, &snapshot, &signals)
        .await
        .unwrap();
    assert_eq!(order.len(), 1);
    assert_eq!(order[0].book_id, weak);
    sqlx::query("UPDATE chapters SET admin_hold=true WHERE book_id=$1")
        .bind(weak)
        .execute(&pool)
        .await
        .unwrap();
    assert!(selected(&store, actor, &digest, &snapshot).await.is_empty());
    assert!(store
        .home_underexposed_cards(actor, &[0; 32], &snapshot)
        .await
        .is_err());
    sqlx::query("UPDATE sessions SET revoked_at=now() WHERE token_hash=$1")
        .bind(digest.as_slice())
        .execute(&pool)
        .await
        .unwrap();
    assert!(store
        .home_underexposed_cards(actor, &digest, &snapshot)
        .await
        .is_err());
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=ANY($1)")
        .bind(vec![weak, strong, unknown, unrelated, observed, blocked])
        .execute(&pool)
        .await
        .unwrap();
}
