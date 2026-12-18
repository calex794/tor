use super::BOOK;
use sqlx::PgPool;
use tor_search::{repositories::showcases::PgShowcases, SearchError};

async fn selected(store: &PgShowcases, ids: &[u64], limit: usize) -> Vec<u64> {
    store
        .live_ranked_public(ids, limit)
        .await
        .unwrap()
        .into_iter()
        .map(|book| book.id)
        .collect()
}

pub(super) async fn verify(pool: &PgPool) {
    // The existing fixture excludes BOOK's owner for account 99801.
    // An unowned backup with a live free publication must fill the gap.
    let backup: i64 = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level)
         VALUES('ci:f04:day-live:backup','ru','F04 rank backup','public','basic')
         RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let chapter: i64 = sqlx::query_scalar(
        "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
         VALUES($1,1,'Rank backup chapter','public','free',0) RETURNING id",
    )
    .bind(backup)
    .fetch_one(pool)
    .await
    .unwrap();
    let version: i64 = sqlx::query_scalar(
        "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
         VALUES($1,1,'Rank backup text') RETURNING id",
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

    let guest = PgShowcases::new(pool.clone());
    let first = u64::try_from(BOOK).unwrap();
    let second = u64::try_from(backup).unwrap();
    let ranked = [first, second];
    assert_eq!(selected(&guest, &ranked, 2).await, ranked);
    assert_eq!(selected(&guest, &ranked, 1).await, vec![first]);
    let digest = [43_u8; 32];
    sqlx::query(
        "INSERT INTO sessions(token_hash,user_id,expires_at)
         VALUES($1,99801,now()+interval '1 hour')",
    )
    .bind(digest.as_slice())
    .execute(pool)
    .await
    .unwrap();
    let reader = PgShowcases::new(pool.clone()).with_session_digest(Some(digest));
    assert_eq!(selected(&reader, &ranked, 1).await, vec![second]);
    sqlx::query("UPDATE sessions SET revoked_at=now() WHERE token_hash=$1")
        .bind(digest.as_slice())
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(selected(&reader, &ranked, 1).await, vec![first]);

    // Cached rank cannot keep a held book or an unpublished chapter visible.
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(BOOK)
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(selected(&guest, &ranked, 1).await, vec![second]);
    sqlx::query("UPDATE chapters SET admin_hold=true WHERE id=$1")
        .bind(chapter)
        .execute(pool)
        .await
        .unwrap();
    assert!(selected(&guest, &ranked, 2).await.is_empty());
    sqlx::query("UPDATE books SET admin_hold=false WHERE id=$1")
        .bind(BOOK)
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(selected(&guest, &ranked, 2).await, vec![first]);
    for invalid in [vec![first, first], vec![0], vec![u64::MAX]] {
        assert_eq!(
            guest.live_ranked_public(&invalid, 1).await,
            Err(SearchError::Invalid)
        );
    }
    let too_many = (1..=513).collect::<Vec<_>>();
    assert_eq!(
        guest.live_ranked_public(&too_many, 1).await,
        Err(SearchError::Invalid)
    );
    assert_eq!(
        guest.live_ranked_public(&ranked, 25).await,
        Err(SearchError::Invalid)
    );
    // Retire only the backup fixture; preserve the shared disposable database.
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(backup)
        .execute(pool)
        .await
        .unwrap();
}
