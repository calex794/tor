use super::{new_book, user_session, AuthorError, PgAuthoring, PgPool};

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn enot_volume_discount_preference_is_off_inherits_and_has_independent_revisions() {
    let url = std::env::var("TEST_DATABASE_URL").expect("PG CI URL");
    assert!(url.ends_with("/tor_ci") && url.contains("127.0.0.1:5432"));
    let pool = PgPool::connect(&url).await.unwrap();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let (owner, digest) = user_session(&pool, "volume-owner", stamp).await;
    let (other, other_digest) = user_session(&pool, "volume-other", stamp).await;
    let repo = PgAuthoring::new(pool.clone());
    let request = new_book(
        &format!("enot-volume-discount:{stamp}"),
        "ru",
        &format!("ENOT volume policy {stamp}"),
        &"y".repeat(43),
    )
    .unwrap();
    let book = repo.create_owned_book(owner, &request).await.unwrap();
    let initial = repo
        .owned_volume_discount(owner, book)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (initial.effective_percent(), initial.account.revision),
        (0, 0)
    );
    assert_eq!((initial.book_revision, initial.override_percent), (0, None));
    assert!(repo
        .owned_volume_discount(other, book)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        repo.update_author_volume_discount(owner, &other_digest, 0, 15)
            .await,
        Err(AuthorError::Forbidden)
    );
    assert_eq!(
        repo.update_author_volume_discount(owner, &digest, 0, 100)
            .await,
        Err(AuthorError::Invalid)
    );
    assert_eq!(
        repo.update_author_chapter_price_default(owner, &digest, 0, 12345)
            .await,
        Ok(1)
    );
    let (a, b) = tokio::join!(
        repo.update_author_volume_discount(owner, &digest, 0, 17),
        repo.update_author_volume_discount(owner, &digest, 0, 17)
    );
    assert!(matches!(
        (a, b),
        (Ok(1), Err(AuthorError::Conflict)) | (Err(AuthorError::Conflict), Ok(1))
    ));
    let inherited = repo
        .owned_volume_discount(owner, book)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (inherited.effective_percent(), inherited.account.revision),
        (17, 1)
    );
    assert_eq!(
        (inherited.book_revision, inherited.override_percent),
        (0, None)
    );
    assert_eq!(
        repo.update_owned_volume_discount(other, &other_digest, book, 0, Some(9))
            .await,
        Err(AuthorError::Missing)
    );
    assert_eq!(
        repo.update_owned_volume_discount(owner, &digest, book, 0, Some(0))
            .await,
        Ok(1)
    );
    assert_eq!(
        repo.update_owned_volume_discount(owner, &digest, book, 0, Some(9))
            .await,
        Err(AuthorError::Conflict)
    );
    let disabled = repo
        .owned_volume_discount(owner, book)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            disabled.effective_percent(),
            disabled.book_revision,
            disabled.override_percent
        ),
        (0, 1, Some(0))
    );
    assert_eq!(
        repo.update_owned_volume_discount(owner, &digest, book, 1, Some(9))
            .await,
        Ok(2)
    );
    let overridden = repo
        .owned_volume_discount(owner, book)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            overridden.effective_percent(),
            overridden.book_revision,
            overridden.override_percent
        ),
        (9, 2, Some(9))
    );
    assert_eq!(
        repo.update_owned_volume_discount(owner, &digest, book, 2, None)
            .await,
        Ok(3)
    );
    let back = repo
        .owned_volume_discount(owner, book)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((back.effective_percent(), back.book_revision), (17, 3));
    assert_eq!(back.override_percent, None);
    let price = repo.author_chapter_price_default(owner).await.unwrap();
    assert_eq!((price.price_minor, price.revision), (12345, 1));
    assert_eq!(
        repo.update_account_price_and_volume(owner, &digest, (1, 0), 999, 19)
            .await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(
        repo.author_chapter_price_default(owner).await.unwrap(),
        price
    );
    assert_eq!(
        repo.update_account_price_and_volume(owner, &digest, (1, 1), 0, 19)
            .await,
        Ok(())
    );
    assert_eq!(
        repo.update_book_price_and_volume(owner, &digest, book, (0, 2), Some(200), Some(20))
            .await,
        Err(AuthorError::Conflict)
    );
    let unchanged = repo
        .owned_chapter_price_default(owner, book)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((unchanged.revision, unchanged.override_minor), (0, None));
    assert_eq!(
        repo.update_book_price_and_volume(owner, &digest, book, (0, 3), Some(200), Some(20))
            .await,
        Ok(())
    );
    let book_price = repo
        .owned_chapter_price_default(owner, book)
        .await
        .unwrap()
        .unwrap();
    let book_policy = repo
        .owned_volume_discount(owner, book)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (book_price.revision, book_price.override_minor),
        (1, Some(200))
    );
    assert_eq!(
        (book_policy.book_revision, book_policy.effective_percent()),
        (4, 20)
    );
    assert_eq!(
        (book_policy.account.percent, book_policy.account.revision),
        (19, 2)
    );
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn enot_volume_discount_creation_saves_once_without_publishing_or_changing_the_account() {
    let url = std::env::var("TEST_DATABASE_URL").expect("PG CI URL");
    assert!(url.ends_with("/tor_ci") && url.contains("127.0.0.1:5432"));
    let pool = PgPool::connect(&url).await.unwrap();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let (owner, digest) = user_session(&pool, "volume-create-owner", stamp).await;
    let (_other, other_digest) = user_session(&pool, "volume-create-other", stamp).await;
    let repo = PgAuthoring::new(pool.clone());
    let request = new_book(
        &format!("enot-volume-create:{stamp}"),
        "ru",
        &format!("ENOT volume create {stamp}"),
        &"y".repeat(43),
    )
    .unwrap();
    assert_eq!(
        repo.update_author_volume_discount(owner, &digest, 0, 17)
            .await,
        Ok(1)
    );
    assert_eq!(
        repo.create_owned_book_with_volume_discount(owner, &other_digest, &request, None, 12)
            .await,
        Err(AuthorError::Forbidden)
    );
    let (a, b) = tokio::join!(
        repo.create_owned_book_with_volume_discount(owner, &digest, &request, None, 12),
        repo.create_owned_book_with_volume_discount(owner, &digest, &request, None, 12)
    );
    let book = a.unwrap();
    assert_eq!(b, Ok(book));
    assert_eq!(
        repo.create_owned_book_with_volume_discount(owner, &digest, &request, None, 0)
            .await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(
        repo.create_owned_book_with_session(owner, &digest, &request)
            .await,
        Err(AuthorError::Conflict)
    );
    let policy = repo
        .owned_volume_discount(owner, book)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            policy.override_percent,
            policy.book_revision,
            policy.effective_percent()
        ),
        (Some(12), 1, 12)
    );
    assert_eq!((policy.account.percent, policy.account.revision), (17, 1));
    let state: (String, String, i64) = sqlx::query_as(
        "SELECT b.visibility,b.visibility_status,
             (SELECT count(*) FROM chapters WHERE book_id=b.id)
         FROM books b WHERE b.id=$1",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        state,
        ("draft".to_owned(), "pending_moderation".to_owned(), 0)
    );
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn state02_pending_price_preferences_are_owner_bound_and_do_not_republish() {
    use tor_books::repositories::postgres::BookAccessPreferences;

    let url = std::env::var("TEST_DATABASE_URL").expect("PG CI URL");
    assert!(url.ends_with("/tor_ci") && url.contains("127.0.0.1:5432"));
    let pool = PgPool::connect(&url).await.unwrap();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let (owner, digest) = user_session(&pool, "pending-price-owner", stamp).await;
    let (other, other_digest) = user_session(&pool, "pending-price-other", stamp).await;
    let repo = PgAuthoring::new(pool.clone());
    let book: i64 = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level,owner_user_id)
         VALUES($1,'ru','Pending prices','public','basic',$2) RETURNING id",
    )
    .bind(format!("ci:state02:prices:{stamp}"))
    .bind(owner)
    .fetch_one(&pool)
    .await
    .unwrap();
    let chapter: i64 = sqlx::query_scalar(
        "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
         VALUES($1,1,'Existing price','public','paid',100) RETURNING id",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE books SET visibility='draft',lifecycle_status='pending_deletion',lifecycle_revision=2
         WHERE id=$1",
    )
    .bind(book)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        repo.update_book_price_and_volume(owner, &digest, book, (0, 0), Some(200), Some(10))
            .await,
        Err(AuthorError::Missing)
    );
    sqlx::query(
        "INSERT INTO book_ordinary_deletion_requests
         (book_id,request_revision,owner_user_id,previous_lifecycle_status,previous_visibility)
         VALUES($1,2,$2,'in_progress','public')",
    )
    .bind(book)
    .bind(owner)
    .execute(&pool)
    .await
    .unwrap();
    assert!(repo
        .owned_chapter_price_default(other, book)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        repo.update_book_price_and_volume(other, &other_digest, book, (0, 0), Some(200), Some(10))
            .await,
        Err(AuthorError::Missing)
    );
    assert_eq!(
        repo.update_book_price_and_volume(owner, &other_digest, book, (0, 0), Some(200), Some(10))
            .await,
        Err(AuthorError::Forbidden)
    );
    assert_eq!(
        repo.update_book_access_preferences(
            owner,
            &digest,
            book,
            BookAccessPreferences {
                age: Some(("basic", "adult", true)),
                guest: None,
                price: (0, Some(999)),
                discount: Some((0, Some(99))),
            },
        )
        .await,
        Err(AuthorError::Missing)
    );
    assert_eq!(
        repo.update_book_access_preferences(
            owner,
            &digest,
            book,
            BookAccessPreferences {
                age: None,
                guest: None,
                price: (0, Some(200)),
                discount: Some((0, Some(10))),
            },
        )
        .await,
        Ok(())
    );
    assert_eq!(
        repo.update_book_price_and_volume(owner, &digest, book, (1, 0), Some(300), Some(20))
            .await,
        Err(AuthorError::Conflict)
    );
    let price = repo
        .owned_chapter_price_default(owner, book)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((price.override_minor, price.revision), (Some(200), 1));
    let volume = repo
        .owned_volume_discount(owner, book)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (volume.override_percent, volume.book_revision),
        (Some(10), 1)
    );
    for status in ["hidden", "blocked"] {
        sqlx::query("UPDATE books SET visibility_status=$2 WHERE id=$1")
            .bind(book)
            .bind(status)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            repo.update_owned_chapter_price_default(owner, &digest, book, 1, Some(999))
                .await,
            Err(AuthorError::Missing)
        );
        assert_eq!(
            repo.update_owned_volume_discount(owner, &digest, book, 1, Some(99))
                .await,
            Err(AuthorError::Missing)
        );
    }
    let facts: (String, String, String, i64, i64, i64) = sqlx::query_as(
        "SELECT b.visibility,b.lifecycle_status,b.access_level,
                b.chapter_price_revision,b.batch_discount_revision,c.price_amount
         FROM books b JOIN chapters c ON c.book_id=b.id WHERE b.id=$1 AND c.id=$2",
    )
    .bind(book)
    .bind(chapter)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        facts,
        (
            "draft".into(),
            "pending_deletion".into(),
            "basic".into(),
            1,
            1,
            100
        )
    );
    sqlx::query(
        "UPDATE books SET visibility_status='active',lifecycle_status='ordinary_deleted',
         lifecycle_revision=3,ordinary_deleted_at=clock_timestamp() WHERE id=$1",
    )
    .bind(book)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        repo.update_book_price_and_volume(owner, &digest, book, (1, 1), Some(300), Some(20))
            .await,
        Err(AuthorError::Missing)
    );
    pool.close().await;
}
