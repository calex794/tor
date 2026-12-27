//! ENOT #1467: price preferences are owner/session bound and never reprice editions.
#[path = "chapter_display_order.rs"]
mod chapter_display_order;
#[path = "chapter_volume_discount.rs"]
mod chapter_volume_discount;
use sqlx::PgPool;
use tor_books::{
    repositories::postgres::PgAuthoring,
    services::authoring::{new_book, AuthorError},
};

async fn user_session(pool: &PgPool, label: &str, marker: u128) -> (i64, [u8; 32]) {
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash,can_create_books)
         VALUES($1,'ENOT price fixture','$argon2id$test',$2) RETURNING id",
    )
    .bind(format!("enot-price-{label}-{marker}@example.test"))
    .bind(label == "owner" || label.ends_with("-owner"))
    .fetch_one(pool)
    .await
    .unwrap();
    let mut digest = [0x73; 32];
    digest[..16].copy_from_slice(&marker.to_be_bytes());
    digest[16..24].copy_from_slice(&user.to_be_bytes());
    sqlx::query(
        "INSERT INTO sessions(token_hash,user_id,expires_at)
         VALUES($1,$2,now()+INTERVAL '1 hour')",
    )
    .bind(digest.as_slice())
    .bind(user)
    .execute(pool)
    .await
    .unwrap();
    (user, digest)
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn enot_price_defaults_live_inheritance_cas_and_no_repricing() {
    let url = std::env::var("TEST_DATABASE_URL").expect("PG CI URL");
    assert!(url.ends_with("/tor_ci") && url.contains("127.0.0.1:5432"));
    let pool = PgPool::connect(&url).await.unwrap();
    let marker = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let (owner, owner_session) = user_session(&pool, "owner", marker).await;
    let (other, other_session) = user_session(&pool, "other", marker).await;
    let repo = PgAuthoring::new(pool.clone());
    let first = repo.author_chapter_price_default(owner).await.unwrap();
    assert_eq!((first.price_minor, first.revision), (0, 0));
    assert_eq!(
        repo.update_author_chapter_price_default(owner, &other_session, 0, 125)
            .await,
        Err(AuthorError::Forbidden)
    );
    let (left, right) = tokio::join!(
        repo.update_author_chapter_price_default(owner, &owner_session, 0, 125),
        repo.update_author_chapter_price_default(owner, &owner_session, 0, 125),
    );
    assert!(matches!(
        (left, right),
        (Ok(1), Err(AuthorError::Conflict)) | (Err(AuthorError::Conflict), Ok(1))
    ));
    let mut request = new_book(
        &format!("enot-price:{marker}"),
        "ru",
        &format!("ENOT price {marker}"),
        &"p".repeat(43),
    )
    .unwrap();
    let book = repo.create_owned_book(owner, &request).await.unwrap();
    let initial = repo
        .owned_chapter_price_default(owner, book)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(initial.effective_minor(), 125);
    assert_eq!(initial.override_minor, None);
    sqlx::query("INSERT INTO book_members(book_id,user_id,role) VALUES($1,$2,'translator')")
        .bind(book)
        .bind(other)
        .execute(&pool)
        .await
        .unwrap();
    assert!(repo
        .owned_chapter_price_default(other, book)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        repo.update_owned_chapter_price_default(other, &other_session, book, 0, Some(1))
            .await,
        Err(AuthorError::Missing)
    );
    assert_eq!(
        repo.update_owned_chapter_price_default(owner, &other_session, book, 0, Some(1))
            .await,
        Err(AuthorError::Forbidden)
    );
    assert_eq!(
        repo.update_owned_chapter_price_default(owner, &owner_session, book, 0, Some(0))
            .await,
        Ok(1)
    );
    assert_eq!(
        repo.update_author_chapter_price_default(owner, &owner_session, 1, 200)
            .await,
        Ok(2)
    );
    let opted_out = repo
        .owned_chapter_price_default(owner, book)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(opted_out.effective_minor(), 0);
    assert_eq!(opted_out.author_minor, 200);
    assert_eq!(
        repo.update_owned_chapter_price_default(owner, &owner_session, book, 0, None)
            .await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(
        repo.update_owned_chapter_price_default(owner, &owner_session, book, 1, None)
            .await,
        Ok(2)
    );
    assert_eq!(
        repo.owned_chapter_price_default(owner, book)
            .await
            .unwrap()
            .unwrap()
            .effective_minor(),
        200
    );
    // The creation payload includes its price override; changing it on
    // retry must conflict, not alter the already created draft.
    request.creation_settings.chapter_price_override_minor = Some(350);
    assert_eq!(
        repo.create_owned_book(owner, &request).await,
        Err(AuthorError::Conflict)
    );
    let mut override_request = new_book(
        &format!("enot-override:{marker}"),
        "ru",
        &format!("ENOT override {marker}"),
        &"q".repeat(43),
    )
    .unwrap();
    override_request
        .creation_settings
        .chapter_price_override_minor = Some(350);
    let second = repo
        .create_owned_book(owner, &override_request)
        .await
        .unwrap();
    assert_eq!(
        repo.create_owned_book(owner, &override_request).await,
        Ok(second)
    );
    assert_eq!(
        repo.owned_chapter_price_default(owner, second)
            .await
            .unwrap()
            .unwrap()
            .effective_minor(),
        350
    );
    let state: (String, i64) = sqlx::query_as(
        "SELECT b.visibility,(SELECT count(*) FROM chapters WHERE book_id=b.id)
         FROM books b WHERE id=$1",
    )
    .bind(second)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(state, ("draft".to_owned(), 0));
    sqlx::query("UPDATE sessions SET revoked_at=clock_timestamp() WHERE token_hash=$1")
        .bind(owner_session.as_slice())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        repo.update_author_chapter_price_default(owner, &owner_session, 2, 1)
            .await,
        Err(AuthorError::Forbidden)
    );
    assert_eq!(
        repo.update_owned_chapter_price_default(owner, &owner_session, book, 2, Some(1))
            .await,
        Err(AuthorError::Forbidden)
    );
    pool.close().await;
}
