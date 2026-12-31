//! Real PG fixture: a never-public URL cannot enter the notification queue.
use sqlx::PgPool;
use tor_search::{domain::indexnow::IndexNowPath, PgSearch};

#[tokio::test]
#[ignore = "requires isolated tor_ci PostgreSQL and migrations"]
async fn seo_scale_indexnow_live_gate_and_stale_claim() {
    let url = std::env::var("TEST_DATABASE_URL").expect("test database URL");
    let pool = PgPool::connect(&url).await.unwrap();
    let db: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(db, "tor_ci");

    let book: i64 = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level)
         VALUES('ci:indexnow:'||gen_random_uuid()::text,'ru','IndexNow fixture','public','basic')
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let path = IndexNowPath::parse(&format!("/books/{book}")).unwrap();
    let search = PgSearch::new(pool.clone());
    assert!(!search
        .indexnow_observe_public(&path, 1, [1; 32], None, true)
        .await
        .unwrap());
    assert!(!search.indexnow_withdraw(&path, 1).await.unwrap());
    let chapter: i64 = sqlx::query_scalar(
        "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level)
         VALUES($1,1,'SEO','public','free') RETURNING id",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    let version: i64 = sqlx::query_scalar(
        "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
         VALUES($1,1,'IndexNow fixture text') RETURNING id",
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

    assert!(search
        .indexnow_observe_public(&path, 1, [1; 32], None, false)
        .await
        .unwrap());
    assert!(search.indexnow_claim(1).await.unwrap().is_empty());
    assert!(search
        .indexnow_observe_public(&path, 1, [2; 32], None, true)
        .await
        .unwrap());
    assert!(!search
        .indexnow_observe_public(&path, 1, [2; 32], None, true)
        .await
        .unwrap());
    let claim = search.indexnow_claim(1).await.unwrap().pop().unwrap();
    assert_eq!(claim.path, path);
    assert!(search.indexnow_claim_current(&claim, 1).await.unwrap());
    assert!(search.indexnow_claim(1).await.unwrap().is_empty());

    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    assert!(!search.indexnow_claim_current(&claim, 1).await.unwrap());
    assert!(search.indexnow_withdraw(&path, 1).await.unwrap());
    assert!(!search.indexnow_finish(&claim, None).await.unwrap());
    let withdrawal = search.indexnow_claim(1).await.unwrap().pop().unwrap();
    assert_eq!(withdrawal.path, path);
    assert!(!withdrawal.public);
    assert!(search.indexnow_claim_current(&withdrawal, 1).await.unwrap());
    assert!(search
        .indexnow_finish(&withdrawal, Some(120))
        .await
        .unwrap());
    assert!(search.indexnow_claim(1).await.unwrap().is_empty());
    assert!(!search.indexnow_finish(&withdrawal, None).await.unwrap());

    sqlx::query("DELETE FROM seo_indexnow_urls WHERE path=$1")
        .bind(path.as_str())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM chapter_publications WHERE chapter_id=$1")
        .bind(chapter)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM chapter_versions WHERE id=$1")
        .bind(version)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM chapters WHERE id=$1")
        .bind(chapter)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM books WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
}
