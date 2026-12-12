//! Exact parity of the two live homepage shelves, not a stale public cache.
use sqlx::PgPool;
use tor_search::{
    repositories::showcases::PgShowcases,
    services::showcases::{HomePublicShelves, HomeShowcases, RecentShowcases, ReleaseShowcases},
    SearchError,
};

async fn check(pg: &PgShowcases, limit: usize) -> HomePublicShelves {
    let batch = HomeShowcases::new(pg).public_shelves(limit).await.unwrap();
    let latest = RecentShowcases::new(pg)
        .latest_added(None, limit)
        .await
        .unwrap();
    let releases = ReleaseShowcases::new(pg)
        .recent_free_releases(limit)
        .await
        .unwrap();
    assert_eq!(batch.latest, latest);
    assert_eq!(batch.releases, releases);
    batch
}

#[tokio::test]
#[ignore = "requires isolated tor_ci PostgreSQL fixtures; run serially"]
async fn home_batch_preserves_order_caps_and_live_authority() {
    let url = std::env::var("TEST_DATABASE_URL").expect("disposable PostgreSQL");
    assert!(url.ends_with("/tor_ci"), "never use a live database");
    let pool = PgPool::connect(&url).await.unwrap();
    let db: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(db, "tor_ci");

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut books = Vec::new();
    for suffix in ["older", "newer"] {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO books(source_identity,target_language,title,visibility,access_level)
             VALUES ($1,'ru',$2,'public','basic') RETURNING id",
        )
        .bind(format!("ci:home-batch:{stamp}:{suffix}"))
        .bind(format!("Home batch {suffix}"))
        .fetch_one(&pool)
        .await
        .unwrap();
        books.push(id);
        // Follow the same real publication path as the existing PG seed.
        // Two free releases for one book must still produce only one card.
        for no in 1..=2_i64 {
            let chapter: i64 = sqlx::query_scalar(
                "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
                 VALUES($1,$2::bigint,'Home batch chapter','public','free',0) RETURNING id",
            )
            .bind(id)
            .bind(no)
            .fetch_one(&pool)
            .await
            .unwrap();
            let version: i64 = sqlx::query_scalar(
                "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
                 VALUES($1,1,'Isolated publication') RETURNING id",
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
        }
    }

    let pg = PgShowcases::new(pool.clone());
    let latest_id = u64::try_from(books[1]).unwrap();
    let first = check(&pg, 1).await;
    assert_eq!(first.latest[0].id, latest_id);
    let all = check(&pg, 24).await;
    for id in &books {
        let id = u64::try_from(*id).unwrap();
        assert!(all.latest.iter().any(|b| b.id == id));
        assert_eq!(all.releases.iter().filter(|b| b.id == id).count(), 1);
    }
    assert_eq!(
        HomeShowcases::new(&pg).public_shelves(0).await,
        Err(SearchError::Invalid)
    );
    assert_eq!(
        HomeShowcases::new(&pg).public_shelves(25).await,
        Err(SearchError::Invalid)
    );

    // The same two shelves must reflect a moderation hold immediately.
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(books[1])
        .execute(&pool)
        .await
        .unwrap();
    let held = check(&pg, 24).await;
    assert!(!held
        .latest
        .iter()
        .chain(&held.releases)
        .any(|b| b.id == latest_id));
    sqlx::query("UPDATE books SET admin_hold=false WHERE id=$1")
        .bind(books[1])
        .execute(&pool)
        .await
        .unwrap();
    let restored = check(&pg, 24).await;
    assert!(restored.latest.iter().any(|b| b.id == latest_id));
    assert!(restored.releases.iter().any(|b| b.id == latest_id));

    // Leave the test books out of later anonymous discovery assertions.
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=ANY($1)")
        .bind(&books)
        .execute(&pool)
        .await
        .unwrap();

    let unavailable = PgPool::connect(&url).await.unwrap();
    unavailable.close().await;
    assert_eq!(
        HomeShowcases::new(&PgShowcases::new(unavailable))
            .public_shelves(12)
            .await,
        Err(SearchError::Unavailable)
    );
}
