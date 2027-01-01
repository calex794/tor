use super::*;
use tor_books::repositories::postgres::PgAuthoring;

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn s020_creator_promo_owner_modes_conflict_and_atomic_pool_validation() {
    let url = database();
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let accounts = PgAccounts::from_pool(catalog.pool());
    let unique = stamp();
    let hash = hash_password(PASSWORD).unwrap();
    let (owner, _) = user(
        &accounts,
        &format!("promo-{unique}@example.invalid"),
        &format!("Promo{unique}"),
        &hash,
    )
    .await;
    let book: i64 = pg(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:s020:{unique}:promo','ru','Promo','draft',{owner},'basic') RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let store = PgAuthoring::new(catalog.pool());
    let initial = store.creator_promo(owner, book).await.unwrap().unwrap();
    assert_eq!(initial.revision, 0);
    assert!(initial.enabled);
    assert_eq!(initial.mode, "popular");
    let other = owner + 1;
    assert!(store.creator_promo(other, book).await.unwrap().is_none());
    for (revision, mode) in [(0, "new"), (1, "random"), (2, "pool"), (3, "popular")] {
        assert!(store
            .save_creator_promo(other, book, revision, true, mode, &[])
            .await
            .is_err());
        store
            .save_creator_promo(owner, book, revision, true, mode, &[])
            .await
            .unwrap();
        assert_eq!(
            store
                .save_creator_promo(owner, book, revision, false, mode, &[])
                .await,
            Err(AuthorError::Conflict)
        );
        let row = store.creator_promo(owner, book).await.unwrap().unwrap();
        assert_eq!(row.revision, revision + 1);
        assert_eq!(row.mode, mode);
    }
    assert!(store
        .save_creator_promo(owner, book, 4, false, "pool", &[i64::MAX])
        .await
        .is_err());
    let row = store.creator_promo(owner, book).await.unwrap().unwrap();
    assert_eq!(row.revision, 4);
    assert!(row.enabled);
    assert_eq!(row.mode, "popular");
}
