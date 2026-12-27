//! Explicit grants and implicit live administrator rights must agree with the writer.
use sqlx::PgPool;
use tor_books::{
    repositories::postgres::PgAuthoring,
    services::authoring::{new_book, AuthorError},
};

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn book_creation_grant_or_administrator_role_is_required() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.ends_with("/tor_ci"), "Never run on production");
    let pool = PgPool::connect(&url).await.unwrap();
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES('create-permission-admin@tor-ci.example','Permission admin','$argon2id$test')
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let author = PgAuthoring::new(pool.clone());
    let first = new_book(
        &format!("tor-ci:creation-permission:{user}:1"),
        "ru",
        "Проверка права администратора",
        &"a".repeat(43),
    )
    .unwrap();
    assert_eq!(
        author.create_owned_book(user, &first).await,
        Err(AuthorError::Forbidden)
    );
    sqlx::query("INSERT INTO account_roles(user_id,role,is_active) VALUES($1,'administrator',true)")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    let book_id = author.create_owned_book(user, &first).await.unwrap();
    let stored: bool = sqlx::query_scalar("SELECT can_create_books FROM users WHERE id=$1")
        .bind(user)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!stored, "administrator must not need a persisted grant");
    sqlx::query(
        "UPDATE account_roles SET is_active=false WHERE user_id=$1 AND role='administrator'",
    )
    .bind(user)
    .execute(&pool)
    .await
    .unwrap();
    let second = new_book(
        &format!("tor-ci:creation-permission:{user}:2"),
        "ru",
        "Проверка отзыва роли",
        &"b".repeat(43),
    )
    .unwrap();
    assert_eq!(
        author.create_owned_book(user, &second).await,
        Err(AuthorError::Forbidden)
    );
    assert!(author.owned_book(user, book_id).await.unwrap().is_some());
    sqlx::query("UPDATE users SET can_create_books=true WHERE id=$1")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    assert!(author.create_owned_book(user, &second).await.is_ok());
}
