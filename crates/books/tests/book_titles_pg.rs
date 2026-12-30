//! S020: owner edits all translated/original aliases without leaking drafts.
use sqlx::PgPool;
use tor_books::repositories::{book_members::PgBookMembers, postgres::PgAuthoring};
use tor_books::services::authoring::AuthorError;
use tor_contracts::access::BookRole;

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn s020_owner_titles_update_claims_atomically_across_languages() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.ends_with("/tor_ci"));
    let pool = PgPool::connect(&url).await.unwrap();
    let marker = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let owner: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES($1,'S020 Titles','$argon2id$test') RETURNING id",
    )
    .bind(format!("s020-title-owner-{marker}@example.test"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let other: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES($1,'S020 Other','$argon2id$test') RETURNING id",
    )
    .bind(format!("s020-title-other-{marker}@example.test"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let title = format!("Первый заголовок {marker}");
    let renamed_title = format!("Обновлённый заголовок {marker}");
    let chinese = format!("修仙之路{marker}");
    let english = format!("The Immortal Path {marker}");
    let book: i64 = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,owner_user_id,
                           visibility,access_level)
         VALUES($1,'ru',$2,$3,'draft','basic') RETURNING id",
    )
    .bind(format!("s020:titles:{marker}"))
    .bind(&title)
    .bind(owner)
    .fetch_one(&pool)
    .await
    .unwrap();
    let repo = PgAuthoring::new(pool.clone());
    assert!(repo.owned_book_titles(other, book).await.unwrap().is_none());
    assert_eq!(
        repo.update_book_titles(other, book, 1, "No", "", ["", "", ""])
            .await,
        Err(AuthorError::Missing)
    );
    assert_eq!(
        repo.update_book_titles(owner, book, 1, &renamed_title, &chinese, [&english, "", ""])
            .await,
        Ok(2)
    );
    assert_eq!(
        repo.update_book_titles(owner, book, 1, "Stale", "", ["", "", ""])
            .await,
        Err(AuthorError::Conflict)
    );
    let claims: Vec<String> = sqlx::query_scalar(
        "SELECT normalized_title FROM book_registration_titles WHERE book_id=$1
         ORDER BY normalized_title",
    )
    .bind(book)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(claims.len(), 3);
    assert!(claims.contains(&chinese.to_lowercase()));
    assert!(claims.contains(&english.to_lowercase()));
    let (visibility, access, revision): (String, String, i64) = sqlx::query_as(
        "SELECT visibility, access_level, title_metadata_revision
                        FROM books WHERE id=$1",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(visibility, "draft");
    assert_eq!(access, "basic");
    assert_eq!(revision, 2);
    let conflict: i64 = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,owner_user_id)
         VALUES($1,'ru',$2,$3) RETURNING id",
    )
    .bind(format!("s020:other:{marker}"))
    .bind(format!("Another book {marker}"))
    .bind(other)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        repo.update_book_titles(other, conflict, 1, "No", &chinese, ["", "", ""])
            .await,
        Err(AuthorError::Conflict)
    );
    // Old books with no claimed aliases also block a new collision.
    let old = format!("Исторический оригинал {marker}");
    sqlx::query("INSERT INTO books(source_identity,target_language,title) VALUES($1,'ru',$2)")
        .bind(format!("s020:old:{marker}"))
        .bind(&old)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        repo.update_book_titles(owner, book, 2, "Different", &old, ["", "", ""])
            .await,
        Err(AuthorError::Conflict)
    );
    let description = repo
        .manageable_book_description(owner, book)
        .await
        .unwrap()
        .unwrap();
    let fingerprint = description.fingerprint();
    assert_eq!(
        repo.update_book_main_properties(
            owner,
            book,
            2,
            ("Different", &old, ["", "", ""]),
            (&fingerprint, "Must roll back"),
        )
        .await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(
        repo.manageable_book_description(owner, book)
            .await
            .unwrap()
            .unwrap()
            .description,
        description.description
    );
    let title_after: String = sqlx::query_scalar("SELECT title FROM books WHERE id=$1")
        .bind(book)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(title_after, renamed_title);
    let _ = sqlx::query("SELECT id FROM books WHERE id=$1")
        .bind(book)
        .fetch_one(&pool)
        .await
        .unwrap();
    let translator: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES($1,'S020 Titles Translator','$argon2id$test') RETURNING id",
    )
    .bind(format!("s020-titles-translator-{marker}@example.test"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let moderator: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES($1,'S020 Titles Moderator','$argon2id$test') RETURNING id",
    )
    .bind(format!("s020-titles-moderator-{marker}@example.test"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let members = PgBookMembers::new(pool.clone());
    members
        .add_collaborator(owner, book, translator, BookRole::Translator)
        .await
        .unwrap();
    members
        .add_collaborator(owner, book, moderator, BookRole::Moderator)
        .await
        .unwrap();
    assert!(repo
        .owned_book_titles(translator, book)
        .await
        .unwrap()
        .is_some());
    assert!(repo
        .owned_book_titles(moderator, book)
        .await
        .unwrap()
        .is_some());
    assert!(repo
        .owned_book_titles(translator, conflict)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        repo.update_book_titles(translator, conflict, 1, "Denied", "", ["", "", ""])
            .await,
        Err(AuthorError::Missing)
    );
    let second_alias = format!("S020 second alias {marker}");
    assert_eq!(
        repo.update_book_titles(
            moderator,
            book,
            2,
            &renamed_title,
            &chinese,
            [&english, &second_alias, ""],
        )
        .await,
        Ok(3)
    );
    assert_eq!(
        repo.update_book_titles(translator, book, 2, "Stale", "", ["", "", ""])
            .await,
        Err(AuthorError::Conflict)
    );
    members
        .revoke_collaborator(owner, book, moderator)
        .await
        .unwrap();
    assert!(repo
        .owned_book_titles(moderator, book)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        repo.update_book_titles(moderator, book, 3, "Denied", "", ["", "", ""])
            .await,
        Err(AuthorError::Missing)
    );
    assert!(repo
        .owned_book_titles(translator, book)
        .await
        .unwrap()
        .is_some());
    sqlx::query("UPDATE books SET admin_hold=TRUE WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    assert!(repo.owned_book_titles(owner, book).await.unwrap().is_none());
    assert_eq!(
        repo.update_book_titles(translator, book, 3, "Held", "", ["", "", ""])
            .await,
        Err(AuthorError::Missing)
    );
    sqlx::query("UPDATE books SET admin_hold=FALSE,is_deleted=TRUE WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    assert!(repo
        .owned_book_titles(translator, book)
        .await
        .unwrap()
        .is_none());
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn s020_main_properties_save_names_and_description_together() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.ends_with("/tor_ci"));
    let pool = PgPool::connect(&url).await.unwrap();
    let marker = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let owner: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES($1,'Main properties','$argon2id$test') RETURNING id",
    )
    .bind(format!("main-properties-{marker}@example.test"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let book: i64 = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,owner_user_id,access_level)
         VALUES($1,'ru',$2,$3,'basic') RETURNING id",
    )
    .bind(format!("main-properties:{marker}"))
    .bind(format!("Original {marker}"))
    .bind(owner)
    .fetch_one(&pool)
    .await
    .unwrap();
    let repo = PgAuthoring::new(pool.clone());
    let initial = repo
        .manageable_book_description(owner, book)
        .await
        .unwrap()
        .unwrap();
    let fingerprint = initial.fingerprint();
    let title = format!("Renamed {marker}");
    let names = (title.as_str(), "", ["", "", ""]);
    assert_eq!(
        repo.update_book_main_properties(owner, book, 1, names, (&fingerprint, "New description"))
            .await,
        Ok(2)
    );
    let saved = repo
        .manageable_book_description(owner, book)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.title, title);
    assert_eq!(saved.description, "New description");
    assert_eq!(
        repo.update_book_main_properties(owner, book, 2, names, (&fingerprint, "Stale"))
            .await,
        Err(AuthorError::Conflict)
    );
    let fingerprint = saved.fingerprint();
    assert_eq!(
        repo.update_book_main_properties(owner, book, 2, names, (&fingerprint, "Only description"))
            .await,
        Ok(2)
    );
    assert_eq!(
        repo.update_book_main_properties(owner, book, 2, names, (&fingerprint, "Stale again"))
            .await,
        Err(AuthorError::Conflict)
    );
    pool.close().await;
}
