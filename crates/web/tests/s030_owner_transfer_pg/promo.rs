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

    let target: i64 = pg(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:s020:{unique}:pool','ru','Pool {unique}','public',{owner},'basic') RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    store
        .save_creator_promo(owner, book, 4, true, "pool", &[target])
        .await
        .unwrap();
    let row = store.creator_promo(owner, book).await.unwrap().unwrap();
    assert!(row.choices.iter().any(|c| c.0 == target && c.2));
    pg(
        &url,
        &format!("UPDATE books SET visibility='draft' WHERE id={target}"),
    );
    let row = store.creator_promo(owner, book).await.unwrap().unwrap();
    assert!(row.choices.iter().all(|c| c.0 != target));
    store
        .save_creator_promo(owner, book, 5, false, "pool", &[])
        .await
        .unwrap();
    pg(
        &url,
        &format!("UPDATE books SET visibility='public' WHERE id={target}"),
    );
    let row = store.creator_promo(owner, book).await.unwrap().unwrap();
    assert!(!row.enabled);
    assert!(row.choices.iter().any(|c| c.0 == target && c.2));
    store
        .save_creator_promo(owner, book, 6, true, "pool", &[])
        .await
        .unwrap();
    let row = store.creator_promo(owner, book).await.unwrap().unwrap();
    assert!(row.choices.iter().all(|c| !c.2));
}

#[test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
fn book_state_audit_reads_migrated_schema() {
    let sql = include_str!("../../../../tools/book_state_audit.sql");
    let report = pg(&database(), sql);
    assert!(report.contains("project_status"));
    assert!(report.contains("previous_lifecycle_status"));
}
