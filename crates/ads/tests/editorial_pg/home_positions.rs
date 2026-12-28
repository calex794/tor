use super::*;
use tor_ads::services::home::HomeShelf;

async fn published_chapter(pool: &PgPool, book: i64) -> (i64, i64) {
    let chapter: i64 = sqlx::query_scalar(
        "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
         VALUES($1,1,'Reading fixture','public','free',0) RETURNING id",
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
    (chapter, version)
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn current_reading_facts_exclude_home_discovery_but_not_guest_campaigns() {
    let mut f = Fixture::new().await;
    let viewer = user(&f.pool, &format!("home-reading-{}", f.stamp), false).await;
    f.extra_owners.push(viewer.user_id);
    let book = f.book("reading-progress", "basic").await;
    let started = f.book("reading-start", "basic").await;
    let completed = f.book("reading-completion", "basic").await;
    let unseen = f.book("reading-unseen", "basic").await;
    let (chapter, version) = published_chapter(&f.pool, book).await;
    let (start_chapter, start_version) = published_chapter(&f.pool, started).await;
    let (end_chapter, end_version) = published_chapter(&f.pool, completed).await;

    sqlx::query(
        "INSERT INTO reader_book_positions
         (user_id,book_id,chapter_id,chapter_no,chapter_revision,version_id,block_index)
         VALUES($1,$2,$3,1,0,$4,1)",
    )
    .bind(viewer.user_id)
    .bind(book)
    .bind(chapter)
    .bind(version)
    .execute(&f.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO reader_chapter_starts
         (user_id,book_id,chapter_id,first_version_id,source_event_id)
         VALUES($1,$2,$3,$4,gen_random_uuid())",
    )
    .bind(viewer.user_id)
    .bind(started)
    .bind(start_chapter)
    .bind(start_version)
    .execute(&f.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO reader_chapter_completions
         (user_id,book_id,chapter_id,first_version_id,source_event_id)
         VALUES($1,$2,$3,$4,gen_random_uuid())",
    )
    .bind(viewer.user_id)
    .bind(completed)
    .bind(end_chapter)
    .bind(end_version)
    .execute(&f.pool)
    .await
    .unwrap();

    let read = [book, started, completed];
    for (index, id) in read.into_iter().chain([unseen]).enumerate() {
        let key = 9200 + u32::try_from(index).unwrap() * 4;
        f.active(id, PromotionSlot::HomePromoStrip, key).await;
        f.active(id, PromotionSlot::HomeFeatured, key + 2).await;
    }
    let service = Editorial::new(&f.store);
    for slot in [PromotionSlot::HomePromoStrip, PromotionSlot::HomeFeatured] {
        let cards = service.cards(Some(&viewer), slot, None).await.unwrap();
        assert!(cards.iter().all(|card| !read.contains(&card.book_id)));
        assert!(cards.iter().any(|card| card.book_id == unseen));
        let guest = service.cards(None, slot, None).await.unwrap();
        assert!(guest.iter().any(|card| read.contains(&card.book_id)));
    }
    let mixed = HomeShelf::new(&f.store).cards(Some(&viewer)).await.unwrap();
    assert!(!mixed.is_empty());
    assert!(mixed.iter().all(|card| !read.contains(&card.book_id())));
    assert!(mixed
        .windows(2)
        .all(|pair| !(pair[0].is_editorial() && pair[1].is_editorial())));

    // Clearing the only saved position restores eligibility for that book.
    sqlx::query("DELETE FROM reader_book_positions WHERE user_id=$1 AND book_id=$2")
        .bind(viewer.user_id)
        .bind(book)
        .execute(&f.pool)
        .await
        .unwrap();
    assert!(service
        .cards(Some(&viewer), PromotionSlot::HomeFeatured, None)
        .await
        .unwrap()
        .iter()
        .any(|card| card.book_id == book));
    f.clean().await;
}
