//! NEwBOO book-statistics facts must survive retry and never leak role data.
#![forbid(unsafe_code)]
use sqlx::PgPool;
use tor_reading::repositories::{
    book_stats::{PgBookStats, RatingStat},
    LikeMutation, PgBookLikes, PgChapterThanks, PgLibrary, ThanksMutation,
};

#[tokio::test]
#[ignore = "requires disposable PostgreSQL tor_ci migrated through SQLx"]
async fn b_stats_pg_book_uniqueness_repeat_visibility_and_purchases() {
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated PostgreSQL URL");
    assert!(url.ends_with("/tor_ci"), "no production SQL");
    let pool = PgPool::connect(&url).await.unwrap();
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES($1,'Book stats reader','$argon2id$fixture') RETURNING id",
    )
    .bind(format!("book-stats-{nonce}@example.invalid"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let owner: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES($1,'Book stats owner','$argon2id$fixture') RETURNING id",
    )
    .bind(format!("book-stats-owner-{nonce}@example.invalid"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let book: i64 = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level,owner_user_id)
         VALUES($1,'ru','История <stats>','public','basic',$2) RETURNING id",
    )
    .bind(format!("ci:bookstats:{nonce}"))
    .bind(owner)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO book_members(book_id,user_id,role,is_active)
         VALUES($1,$2,'owner',true) ON CONFLICT DO NOTHING",
    )
    .bind(book)
    .bind(owner)
    .execute(&pool)
    .await
    .unwrap();
    let mut chapter_ids = Vec::new();
    for number in 1..=10_i32 {
        let chapter: i64 = sqlx::query_scalar(
            "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
             VALUES($1,$2,'Глава','public','free',0) RETURNING id",
        )
        .bind(book)
        .bind(number)
        .fetch_one(&pool)
        .await
        .unwrap();
        let version: i64 = sqlx::query_scalar(
            "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
             VALUES($1,1,'test') RETURNING id",
        )
        .bind(chapter)
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO chapter_publications(chapter_id,version_id) VALUES($1,$2)")
            .bind(chapter)
            .bind(version)
            .execute(&pool)
            .await
            .unwrap();
        chapter_ids.push(chapter);
    }
    let second_user: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES($1,'Second stats reader','$argon2id$fixture') RETURNING id",
    )
    .bind(format!("book-stats-second-{nonce}@example.invalid"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let thanks = PgChapterThanks::new(pool.clone());
    assert_eq!(
        thanks
            .thank_visible_free(user, chapter_ids[0])
            .await
            .unwrap(),
        ThanksMutation::Added
    );
    assert_eq!(
        thanks
            .thank_visible_free(user, chapter_ids[0])
            .await
            .unwrap(),
        ThanksMutation::Repeated
    );
    assert_eq!(
        thanks
            .thank_visible_free(second_user, chapter_ids[0])
            .await
            .unwrap(),
        ThanksMutation::Added
    );
    assert_eq!(
        thanks
            .thank_visible_free(user, chapter_ids[1])
            .await
            .unwrap(),
        ThanksMutation::Added
    );
    // A repeated bookmark and a removed bookmark must not inflate live totals.
    let bookmarks = PgLibrary::new(pool.clone());
    bookmarks.add_book(user, book).await.unwrap();
    bookmarks.add_book(user, book).await.unwrap();
    bookmarks.add_book(second_user, book).await.unwrap();
    bookmarks.remove_book(second_user, book).await.unwrap();
    let likes = PgBookLikes::new(pool.clone());
    assert_eq!(
        likes.set_like(user, book, true).await.unwrap(),
        LikeMutation::Added
    );
    assert_eq!(
        likes.set_like(user, book, true).await.unwrap(),
        LikeMutation::AlreadyLiked
    );
    assert_eq!(
        likes.set_like(second_user, book, true).await.unwrap(),
        LikeMutation::Added
    );
    assert_eq!(
        likes.set_like(second_user, book, false).await.unwrap(),
        LikeMutation::Removed
    );

    // F-05 records are inserted directly for this read-model test.
    // Authorization and completion prerequisites have their own F-05 tests.
    sqlx::query(
        "INSERT INTO user_book_star_ratings(user_id,book_id,rating_kind,rating)
         VALUES($1,$2,'work',5),($3,$2,'work',2),($1,$2,'translation',4)",
    )
    .bind(user)
    .bind(book)
    .bind(second_user)
    .execute(&pool)
    .await
    .unwrap();
    let repo = PgBookStats::new(pool.clone());
    for chapter in &chapter_ids {
        repo.record_open(*chapter, Some(user)).await.unwrap();
    }
    repo.record_open(chapter_ids[0], Some(user)).await.unwrap();
    repo.record_open(chapter_ids[0], None).await.unwrap();
    let report = repo.report(book, None).await.unwrap().unwrap();
    assert_eq!(report.opens, 12);
    assert_eq!(report.thanks, 3);
    assert_eq!(report.bookmarks, 1);
    assert_eq!(report.likes, 1);
    assert_eq!(report.work_rating, RatingStat { sum: 7, votes: 2 });
    assert_eq!(report.work_rating.average().as_deref(), Some("3.50"));
    assert_eq!(report.translation_rating, RatingStat { sum: 4, votes: 1 });
    assert_eq!(report.translation_rating.average().as_deref(), Some("4.00"));
    // Same facts on the current owner's list, without exposing reader data.
    let mut owner_digest = [91_u8; 32];
    let mut participant_digest = [92_u8; 32];
    owner_digest[..8].copy_from_slice(&owner.to_be_bytes());
    participant_digest[..8].copy_from_slice(&second_user.to_be_bytes());
    for (actor, digest) in [(owner, owner_digest), (second_user, participant_digest)] {
        sqlx::query("INSERT INTO sessions(token_hash,user_id,expires_at) VALUES($1,$2,now()+interval '1 hour')")
            .bind(digest.as_slice()).bind(actor).execute(&pool).await.unwrap();
    }
    assert_eq!(repo.workspace_overview_opens(owner, &owner_digest).await.unwrap(), Some(12));
    assert_eq!(repo.workspace_overview_opens(second_user, &participant_digest).await.unwrap(), None);
    let card = repo.owner_card_summaries(owner, &[book]).await.unwrap();
    let card = card.get(&book).unwrap();
    assert_eq!(card.opens_today, 12);
    assert_eq!(card.thanks, report.thanks);
    assert_eq!(card.work, report.work_rating);
    assert_eq!(card.translation, report.translation_rating);
    assert!(repo
        .owner_card_summaries(second_user, &[book])
        .await
        .unwrap()
        .is_empty());
    let ranked = repo.owner_order_opens(owner, &[book]).await.unwrap();
    assert_eq!(ranked.get(&book), Some(&card.opens_today));
    assert!(repo
        .owner_order_opens(second_user, &[book])
        .await
        .unwrap()
        .is_empty());
    assert!(repo
        .workspace_card_summaries(second_user, &[book])
        .await
        .unwrap()
        .is_empty());
    sqlx::query(
        "INSERT INTO book_members(book_id,user_id,role,is_active) VALUES($1,$2,'translator',true)",
    )
    .bind(book)
    .bind(second_user)
    .execute(&pool)
    .await
    .unwrap();
    let participant = repo
        .workspace_card_summaries(second_user, &[book])
        .await
        .unwrap();
    assert_eq!(participant.get(&book), Some(card));
    assert_eq!(repo.workspace_overview_opens(second_user, &participant_digest).await.unwrap(), Some(12));
    let rank = repo
        .workspace_order_opens(second_user, &[book])
        .await
        .unwrap();
    assert_eq!(rank.get(&book), Some(&card.opens_today));
    assert!(repo
        .owner_card_summaries(second_user, &[book])
        .await
        .unwrap()
        .is_empty());
    sqlx::query("UPDATE book_members SET is_active=false WHERE book_id=$1 AND user_id=$2")
        .bind(book)
        .bind(second_user)
        .execute(&pool)
        .await
        .unwrap();
    assert!(repo
        .workspace_card_summaries(second_user, &[book])
        .await
        .unwrap()
        .is_empty());
    assert_eq!(repo.workspace_overview_opens(second_user, &participant_digest).await.unwrap(), None);
    assert_eq!(repo.workspace_overview_opens(owner, &participant_digest).await.unwrap(), None);
    assert_eq!(report.chapters[0].thanks, 2);
    assert_eq!(report.chapters[1].thanks, 1);
    assert_eq!(report.top_by_thanks.first().map(|row| row.count), Some(2));
    assert_eq!(report.daily.iter().map(|day| day.thanks).sum::<i64>(), 3);
    assert_eq!(report.unique_registered, 1);
    assert_eq!(report.anonymous_opens, 1);
    assert_eq!(report.repeat_authenticated, 1);
    assert_eq!(report.chapters.len(), 10);
    assert!(report.chapters.iter().all(|c| c.unique_registered == 1));
    assert_eq!(report.chapters[0].opens, 3);
    assert_eq!(report.chapters[0].repeat_authenticated, 1);
    assert_eq!(report.top_by_opens.first().map(|row| row.count), Some(3));
    assert!(report.top_by_purchases.is_empty());
    let next = repo
        .report(book, Some((5, chapter_ids[4])))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next.chapters.len(), 5);
    assert!(next.chapters.iter().all(|chapter| chapter.number > 5));
    assert_eq!(next.thanks, 3);
    assert_eq!(next.bookmarks, 1);
    assert_eq!(next.likes, 1);
    assert_eq!(next.work_rating, RatingStat { sum: 7, votes: 2 });
    assert_eq!(next.top_by_thanks.first().map(|row| row.count), Some(2));
    // Book holding must suppress further telemetry; history stays private for
    // moderation but the public reader must never start another open.
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    repo.record_open(chapter_ids[0], Some(user)).await.unwrap();
    assert!(repo.report(book, None).await.unwrap().is_none());
    assert!(repo
        .owner_card_summaries(owner, &[book])
        .await
        .unwrap()
        .is_empty());
    // CASCADE deletes the per-reader identity when user is removed.
    sqlx::query("DELETE FROM users WHERE id=$1")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM book_open_readers WHERE book_id=$1")
        .bind(book)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
    let remaining_thanks: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM chapter_thanks WHERE book_id=$1")
            .bind(book)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(remaining_thanks, 1, "other reader's thanks must survive");
    let other_stars: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM user_book_star_ratings WHERE book_id=$1")
            .bind(book)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        other_stars, 1,
        "erasure must retain only the other reader's vote"
    );
    let bookmarks_after_delete: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM reader_library_items WHERE book_id=$1")
            .bind(book)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(bookmarks_after_delete, 0);
    let remaining_likes: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM book_likes WHERE book_id=$1")
            .bind(book)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(remaining_likes, 0, "deleted reader's like must disappear");
    sqlx::query("DELETE FROM users WHERE id=$1")
        .bind(second_user)
        .execute(&pool)
        .await
        .unwrap();
    let after_delete: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM chapter_thanks WHERE book_id=$1")
            .bind(book)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(after_delete, 0);
    // Transactional counters have no resurrected reader identity.
    pool.close().await;
}
