//! B-01/B-02: a real owner creates one draft, protected against retries.
#[path = "authoring_pg/chapter_price_defaults.rs"]
mod chapter_price_defaults;
#[path = "authoring_pg/guest_reading.rs"]
mod guest_reading;
#[path = "authoring_pg/pg_outage.rs"]
mod pg_outage;
use sqlx::{PgPool, Row};
use tor_books::{
    repositories::postgres::PgAuthoring,
    services::authoring::{new_book, AuthorError},
};

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn b_01_owner_draft_is_private_and_idempotent() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.ends_with("/tor_ci"), "Never run on production");
    let pool = PgPool::connect(&url).await.expect("PG connect");
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized, display_name, password_hash)
         VALUES('b01_owner@tor-ci.example','B01 Owner','$argon2id$test')
         ON CONFLICT(email_normalized) DO UPDATE SET display_name=EXCLUDED.display_name
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("fixture");
    let other: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized, display_name, password_hash)
         VALUES('b01_other@tor-ci.example','B01 Other','$argon2id$test')
         ON CONFLICT(email_normalized) DO UPDATE SET display_name=EXCLUDED.display_name
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("fixture");
    let author = PgAuthoring::new(pool.clone());
    let key = "b".repeat(43);
    let identity = format!("tor-ci:b01:{user}");
    let draft = new_book(&identity, "ru", "Первый черновик", &key).unwrap();
    let book_id = author.create_owned_book(user, &draft).await.unwrap();
    assert_eq!(
        author.create_owned_book(user, &draft).await.unwrap(),
        book_id
    );
    assert_eq!(
        author
            .owned_book(user, book_id)
            .await
            .unwrap()
            .unwrap()
            .title,
        "Первый черновик"
    );
    assert!(author.owned_book(other, book_id).await.unwrap().is_none());
    let visible: Option<i64> =
        sqlx::query_scalar("SELECT id FROM books WHERE id=$1 AND visibility='public'")
            .bind(book_id)
            .fetch_optional(&pool)
            .await
            .unwrap();
    assert!(visible.is_none(), "new books must stay drafts");
    let changed = new_book(&identity, "ru", "Подменённый заголовок", &key).unwrap();
    assert_eq!(
        author.create_owned_book(user, &changed).await,
        Err(AuthorError::Conflict)
    );
    let distinct_key = "c".repeat(43);
    let duplicate = new_book(&identity, "ru", "Первый черновик", &distinct_key).unwrap();
    assert_eq!(
        author.create_owned_book(user, &duplicate).await,
        Err(AuthorError::Conflict),
        "canonical identity must be unique"
    );
    let row = sqlx::query("SELECT owner_user_id,visibility,access_level FROM books WHERE id=$1")
        .bind(book_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(row.get::<i64, _>("owner_user_id"), user);
    assert_eq!(row.get::<String, _>("visibility"), "draft");
    assert_eq!(row.get::<String, _>("access_level"), "basic");
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn b_03_04_free_chapter_then_deliberate_book_release() {
    use tor_books::services::authoring::{save_chapter, SaveChapterRequest};

    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.ends_with("/tor_ci"), "Never run on production");
    let pool = PgPool::connect(&url).await.expect("PG connect");
    let author = PgAuthoring::new(pool.clone());
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES ('b03-owner@tor-ci.example','Chapter Owner','$argon2id$test')
         ON CONFLICT(email_normalized) DO UPDATE SET display_name=EXCLUDED.display_name
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("owner fixture");
    let outsider: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES ('b03-outsider@tor-ci.example','Outsider','$argon2id$test')
         ON CONFLICT(email_normalized) DO UPDATE SET display_name=EXCLUDED.display_name
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("outsider fixture");
    let book_key = "k".repeat(43);
    let chapter_key = "m".repeat(43);
    let book = new_book(
        &format!("tor-ci:b03:{user}"),
        "ru",
        "Реальная книга",
        &book_key,
    )
    .unwrap();
    let book_id = author.create_owned_book(user, &book).await.unwrap();
    assert_eq!(
        author.release_book(user, book_id).await,
        Err(AuthorError::Conflict),
        "an empty book cannot be published"
    );
    let first = save_chapter(SaveChapterRequest {
        book_id: book_id as u64,
        chapter_id: None,
        number: 1,
        expected_revision: 0,
        title: "Первая глава",
        body: "Реальный Markdown-текст",
        access: "free",
        price_amount: 0,
        command_key: &chapter_key,
    })
    .unwrap();
    assert_eq!(
        author.create_free_chapter(outsider, &first).await,
        Err(AuthorError::Missing),
        "another account cannot add a chapter"
    );
    let saved = author.create_free_chapter(user, &first).await.unwrap();
    assert_eq!(saved.revision, 1);
    assert_eq!(
        author.create_free_chapter(user, &first).await.unwrap(),
        saved,
        "exact replay must return the existing chapter/version"
    );
    let altered = save_chapter(SaveChapterRequest {
        body: "Изменённый текст",
        ..SaveChapterRequest {
            book_id: book_id as u64,
            chapter_id: None,
            number: 1,
            expected_revision: 0,
            title: "Первая глава",
            body: "Реальный Markdown-текст",
            access: "free",
            price_amount: 0,
            command_key: &chapter_key,
        }
    })
    .unwrap();
    assert_eq!(
        author.create_free_chapter(user, &altered).await,
        Err(AuthorError::Conflict),
        "same command key with different body cannot silently overwrite"
    );
    let version_body: String =
        sqlx::query_scalar("SELECT body_markdown FROM chapter_versions WHERE id=$1")
            .bind(saved.version_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(version_body, "Реальный Markdown-текст");
    let book_status: String = sqlx::query_scalar("SELECT visibility FROM books WHERE id=$1")
        .bind(book_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(book_status, "draft", "saving a chapter is not book release");
    let released_events: i64 =
        sqlx::query_scalar("SELECT count(*) FROM chapter_first_release_events WHERE chapter_id=$1")
            .bind(saved.chapter_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        released_events, 0,
        "hidden book has no public release event"
    );
    assert_eq!(
        author.release_book(outsider, book_id).await,
        Err(AuthorError::Missing),
        "only the owner can release"
    );
    author.release_book(user, book_id).await.unwrap();
    author.release_book(user, book_id).await.unwrap();
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM chapter_first_release_events WHERE chapter_id=$1")
            .bind(saved.chapter_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 1, "one first release event, even on repeat");
    let release_creator: Option<i64> = sqlx::query_scalar(
        "SELECT creator_user_id FROM chapter_first_release_events WHERE chapter_id=$1",
    )
    .bind(saved.chapter_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        release_creator,
        Some(user),
        "first release of a draft book must snapshot its verified owner"
    );
    let late_key = "n".repeat(43);
    let late_chapter = save_chapter(SaveChapterRequest {
        book_id: book_id as u64,
        chapter_id: None,
        number: 2,
        expected_revision: 0,
        title: "Новая глава после публикации",
        body: "Не публиковать автоматически",
        access: "free",
        price_amount: 0,
        command_key: &late_key,
    })
    .unwrap();
    assert_eq!(
        author.create_free_chapter(user, &late_chapter).await,
        Err(AuthorError::Conflict),
        "saving a chapter after book release must not publish without confirmation"
    );
    let unexpected: Option<i64> =
        sqlx::query_scalar("SELECT id FROM chapters WHERE book_id=$1 AND chapter_no=2")
            .bind(book_id)
            .fetch_optional(&pool)
            .await
            .unwrap();
    assert!(unexpected.is_none(), "no partially created public chapter");
    let public_title: Option<String> = sqlx::query_scalar(
        "SELECT b.title FROM books b
         JOIN chapters c ON c.book_id=b.id
         JOIN chapter_publications p ON p.chapter_id=c.id
         JOIN chapter_versions v ON v.id=p.version_id
         WHERE b.id=$1 AND b.visibility='public' AND NOT b.admin_hold
           AND c.visibility='public' AND c.access_level='free'
           AND v.body_markdown='Реальный Markdown-текст'",
    )
    .bind(book_id)
    .fetch_optional(&pool)
    .await
    .unwrap();
    assert_eq!(public_title.as_deref(), Some("Реальная книга"));
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn b_04_draft_chapter_cas_preserves_history_and_rejects_public_edits() {
    use tor_books::services::authoring::{save_chapter, SaveChapterRequest};

    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.ends_with("/tor_ci"), "Never use production");
    let pool = PgPool::connect(&url).await.expect("PG connect");
    let author = PgAuthoring::new(pool.clone());
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES ('b04-owner@tor-ci.example','B04 Owner','$argon2id$test')
         ON CONFLICT(email_normalized) DO UPDATE SET display_name=EXCLUDED.display_name
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let outsider: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES ('b04-other@tor-ci.example','B04 Other','$argon2id$test')
         ON CONFLICT(email_normalized) DO UPDATE SET display_name=EXCLUDED.display_name
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let book = new_book(
        &format!("tor-ci:b04-draft:{user}"),
        "ru",
        "Черновик с версиями",
        &"q".repeat(43),
    )
    .unwrap();
    let book_id = author.create_owned_book(user, &book).await.unwrap();
    let first = save_chapter(SaveChapterRequest {
        book_id: book_id as u64,
        chapter_id: None,
        number: 1,
        expected_revision: 0,
        title: "Первая глава",
        body: "Исходный текст",
        access: "free",
        price_amount: 0,
        command_key: &"v".repeat(43),
    })
    .unwrap();
    let initial = author.create_free_chapter(user, &first).await.unwrap();
    let edit = |body: &str, title: &str, rev: i64, key: &str| {
        save_chapter(SaveChapterRequest {
            book_id: book_id as u64,
            chapter_id: Some(initial.chapter_id as u64),
            number: 1,
            expected_revision: rev,
            title,
            body,
            access: "free",
            price_amount: 0,
            command_key: key,
        })
        .unwrap()
    };
    let key_a = "w".repeat(43);
    let key_b = "x".repeat(43);
    let a = edit("Редакция А", "Первая глава", 1, &key_a);
    let stale = edit("Редакция Б", "Первая глава", 1, &key_b);
    assert_eq!(
        author.edit_unpublished_free_chapter(outsider, &a).await,
        Err(AuthorError::Missing)
    );
    let saved = author
        .edit_unpublished_free_chapter(user, &a)
        .await
        .unwrap();
    assert_eq!(saved.revision, 2);
    assert_ne!(saved.version_id, initial.version_id);
    assert_eq!(
        author
            .edit_unpublished_free_chapter(user, &a)
            .await
            .unwrap(),
        saved,
        "exact retry must return prior version"
    );
    let altered = edit("Подмена", "Первая глава", 1, &key_a);
    assert_eq!(
        author.edit_unpublished_free_chapter(user, &altered).await,
        Err(AuthorError::Conflict),
        "same key with changed text must conflict"
    );
    assert_eq!(
        author.edit_unpublished_free_chapter(user, &stale).await,
        Err(AuthorError::Conflict),
        "stale tab must never overwrite the winner"
    );
    let previous_body: String =
        sqlx::query_scalar("SELECT body_markdown FROM chapter_versions WHERE id=$1")
            .bind(initial.version_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        previous_body, "Исходный текст",
        "past versions are immutable"
    );

    let unchanged_key = "y".repeat(43);
    let unchanged = edit("Редакция А", "Первая глава", 2, &unchanged_key);
    assert_eq!(
        author
            .edit_unpublished_free_chapter(user, &unchanged)
            .await
            .unwrap(),
        saved,
        "saving identical text/title does not create a revision"
    );
    let title_key = "z".repeat(43);
    let title_edit = edit("Редакция А", "Новое название", 2, &title_key);
    let title_saved = author
        .edit_unpublished_free_chapter(user, &title_edit)
        .await
        .unwrap();
    assert_eq!(title_saved.revision, 3);
    assert_eq!(title_saved.version_id, saved.version_id);

    let revert_key = "u".repeat(43);
    let revert = edit("Исходный текст", "Новое название", 3, &revert_key);
    let reverted = author
        .edit_unpublished_free_chapter(user, &revert)
        .await
        .unwrap();
    assert_eq!(reverted.revision, 4);
    assert_eq!(
        reverted.version_id, initial.version_id,
        "returning to a historical body reuses its immutable version"
    );
    let version_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM chapter_versions WHERE chapter_id=$1")
            .bind(initial.chapter_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(version_count, 2);

    // Two simultaneous tabs submit different edits against the same revision.
    let first_race_key = "j".repeat(43);
    let second_race_key = "k".repeat(43);
    let race_a = edit("Параллельная А", "Новое название", 4, &first_race_key);
    let race_b = edit("Параллельная Б", "Новое название", 4, &second_race_key);
    let (result_a, result_b) = tokio::join!(
        author.edit_unpublished_free_chapter(user, &race_a),
        author.edit_unpublished_free_chapter(user, &race_b)
    );
    assert_eq!(
        usize::from(result_a.is_ok()) + usize::from(result_b.is_ok()),
        1,
        "only one contender may update the expected revision"
    );
    assert!(result_a == Err(AuthorError::Conflict) || result_b == Err(AuthorError::Conflict));
    let winner = result_a.or(result_b).unwrap();
    assert_eq!(winner.revision, 5);

    author.release_book(user, book_id).await.unwrap();
    let after_key = "l".repeat(43);
    let post_release = edit("Тихая замена", "Новое название", 5, &after_key);
    assert_eq!(
        author
            .edit_unpublished_free_chapter(user, &post_release)
            .await,
        Err(AuthorError::Conflict),
        "editing published pointer must require an explicit release workflow"
    );
    let public_version: i64 =
        sqlx::query_scalar("SELECT version_id FROM chapter_publications WHERE chapter_id=$1")
            .bind(initial.chapter_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(public_version, winner.version_id);
    let first_release_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM chapter_first_release_events WHERE chapter_id=$1")
            .bind(initial.chapter_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(first_release_count, 1);
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn b_01_author_genres_are_owner_written_and_retry_safe() {
    use tor_books::services::authoring::new_book_with_discovery;
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.ends_with("/tor_ci"), "never mutate production");
    let pool = PgPool::connect(&url).await.unwrap();
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES ('b01-metadata@tor-ci.example','Metadata Owner','$argon2id$test')
         ON CONFLICT (email_normalized) DO UPDATE SET display_name=EXCLUDED.display_name
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let key = "z".repeat(43);
    let identity = format!("ci:b01:metadata:{user}");
    let book = new_book_with_discovery(&identity, "ru", "Проза", &key, "Авторка", "Фэнтези, Роман")
        .unwrap();
    let author = PgAuthoring::new(pool.clone());
    let id = author.create_owned_book(user, &book).await.unwrap();
    assert_eq!(author.create_owned_book(user, &book).await, Ok(id));
    let row = sqlx::query(
        "SELECT author_name, genres, visibility FROM books WHERE id=$1 AND owner_user_id=$2",
    )
    .bind(id)
    .bind(user)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(row.get::<String, _>("author_name"), "Авторка");
    assert_eq!(
        row.get::<Vec<String>, _>("genres"),
        vec!["фэнтези", "роман"]
    );
    assert_eq!(row.get::<String, _>("visibility"), "draft");
    let changed =
        new_book_with_discovery(&identity, "ru", "Проза", &key, "Подмена", "Фэнтези").unwrap();
    assert_eq!(
        author.create_owned_book(user, &changed).await,
        Err(AuthorError::Conflict)
    );
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn b_01_tags_fandoms_owner_writes_canonical_metadata_and_rejects_replay_change() {
    use tor_books::services::authoring::{new_book_with_taxonomy, TaxonomyFields};
    let url = std::env::var("TEST_DATABASE_URL").expect("test URL");
    assert!(url.ends_with("/tor_ci"), "Never run on production");
    let pool = PgPool::connect(&url).await.unwrap();
    let owner: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES ('f02-tags-owner@tor-ci.example','F02 Owner','$argon2id$test')
         ON CONFLICT(email_normalized) DO UPDATE SET display_name=EXCLUDED.display_name
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let repo = PgAuthoring::new(pool.clone());
    let key = "t".repeat(43);
    let identity = format!("ci:f02:book-owner:{owner}");
    let request = new_book_with_taxonomy(
        &identity,
        "ru",
        "Книга тегов",
        &key,
        "Автор",
        "Фэнтези",
        TaxonomyFields {
            tags: " Магия, магия, Научная фантастика ",
            fandoms: "Звёздные войны",
        },
    )
    .unwrap();
    let id = repo.create_owned_book(owner, &request).await.unwrap();
    assert_eq!(repo.create_owned_book(owner, &request).await, Ok(id));
    let (visibility, tags, fandoms): (String, Vec<String>, Vec<String>) =
        sqlx::query_as("SELECT visibility,tags,fandoms FROM books WHERE id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(visibility, "draft");
    assert_eq!(tags, vec!["магия", "научная фантастика"]);
    assert_eq!(fandoms, vec!["звёздные войны"]);
    let changed = new_book_with_taxonomy(
        &identity,
        "ru",
        "Книга тегов",
        &key,
        "Автор",
        "Фэнтези",
        TaxonomyFields {
            tags: "Другой тег",
            fandoms: "Звёздные войны",
        },
    )
    .unwrap();
    assert_eq!(
        repo.create_owned_book(owner, &changed).await,
        Err(AuthorError::Conflict)
    );
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn b_01_expanded_taxonomy_survives_postgres_and_enforces_bound() {
    use tor_books::services::authoring::{
        new_book_with_taxonomy, TaxonomyFields, MAX_BOOK_TAXONOMY_TERMS,
    };
    let url = std::env::var("TEST_DATABASE_URL").expect("test URL");
    assert!(url.ends_with("/tor_ci"), "never mutate production");
    let pool = PgPool::connect(&url).await.unwrap();
    let owner: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES ('expanded-taxonomy@tor-ci.example','Taxonomy Owner','$argon2id$test')
         ON CONFLICT(email_normalized) DO UPDATE SET display_name=EXCLUDED.display_name
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let labels = (0..MAX_BOOK_TAXONOMY_TERMS)
        .map(|index| format!("тег {index}"))
        .collect::<Vec<_>>();
    let raw = labels.join(", ");
    let fandom = "Marvel Comics / Marvel Universe / Вселенная Марвел";
    let request = new_book_with_taxonomy(
        &format!("ci:expanded-taxonomy:{owner}"),
        "ru",
        "Расширенная таксономия",
        &"q".repeat(43),
        "",
        &raw,
        TaxonomyFields {
            tags: &raw,
            fandoms: fandom,
        },
    )
    .unwrap();
    let author = PgAuthoring::new(pool.clone());
    let id = author.create_owned_book(owner, &request).await.unwrap();
    assert_eq!(author.create_owned_book(owner, &request).await, Ok(id));
    let stored: (Vec<String>, Vec<String>, Vec<String>) =
        sqlx::query_as("SELECT genres,tags,fandoms FROM books WHERE id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored.0, labels);
    assert_eq!(stored.1, labels);
    assert_eq!(stored.2, vec![fandom.to_lowercase()]);
    // Each database constraint must still reject oversized, empty and NULL labels.
    for field in ["genres", "tags", "fandoms"] {
        for invalid in [
            "array_fill('label'::text, ARRAY[17])",
            "ARRAY['']::text[]",
            "ARRAY[NULL]::text[]",
        ] {
            let sql = format!("UPDATE books SET {field}={invalid} WHERE id=$1");
            let error = sqlx::query(&sql)
                .bind(id)
                .execute(&pool)
                .await
                .unwrap_err();
            assert_eq!(
                error.as_database_error().and_then(|db| db.code()).as_deref(),
                Some("23514")
            );
        }
    }
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn b_12_private_chapter_keyset_covers_501_chapters_without_leaks() {
    use std::time::{SystemTime, UNIX_EPOCH};
    use tor_books::services::authoring::OwnedChapterCursor;

    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.ends_with("/tor_ci"), "never use production database");
    let pool = PgPool::connect(&url).await.expect("PostgreSQL 18");
    let owner = PgAuthoring::new(pool.clone());
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("time")
        .as_nanos();
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES ($1, 'Long book owner', '$argon2id$test') RETURNING id",
    )
    .bind(format!("b12-{nonce}@tor-ci.example"))
    .fetch_one(&pool)
    .await
    .expect("owner");
    let outsider: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES ($1, 'Other reader', '$argon2id$test') RETURNING id",
    )
    .bind(format!("b12-foreign-{nonce}@tor-ci.example"))
    .fetch_one(&pool)
    .await
    .expect("outsider");
    let book = new_book(
        &format!("tor-ci:b12:{nonce}"),
        "ru",
        "501 глава",
        &"z".repeat(43),
    )
    .expect("book identity");
    let book_id = owner
        .create_owned_book(user, &book)
        .await
        .expect("create book");
    sqlx::query(
        "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
         SELECT $1, n, ('Глава ' || n::text), 'draft', 'free', 0
         FROM generate_series(1,501) AS n",
    )
    .bind(book_id)
    .execute(&pool)
    .await
    .expect("501 chapters");

    let foreign = owner
        .list_owned_chapters_page(outsider, book_id, None)
        .await
        .expect("private filter");
    assert!(
        foreign.chapters.is_empty(),
        "foreign user must see no chapters"
    );
    assert_eq!(
        owner
            .list_owned_chapters(user, book_id)
            .await
            .unwrap()
            .len(),
        200,
        "legacy callers retain their bounded response"
    );
    let mut next: Option<OwnedChapterCursor> = None;
    let mut count = 0;
    let mut last = 0;
    let mut pages = 0;
    loop {
        let page = owner
            .list_owned_chapters_page(user, book_id, next)
            .await
            .expect("owner page");
        assert!(!page.chapters.is_empty());
        assert!(page.chapters.len() <= 100);
        for chapter in page.chapters {
            assert!(chapter.number > last, "strict chapter order across pages");
            last = chapter.number;
            count += 1;
        }
        pages += 1;
        next = page.next;
        if next.is_none() {
            break;
        }
        assert!(pages < 7, "cursor must advance");
    }
    assert_eq!(count, 501);
    assert_eq!(last, 501);
    assert_eq!(pages, 6);
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn b_02_registration_persists_source_and_rejects_duplicate_titles() {
    use tor_books::services::book_registration::{
        source_identity, with_registration_metadata, RegistrationFields,
    };
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.ends_with("/tor_ci"), "Never run on production");
    let pool = PgPool::connect(&url).await.expect("PG connect");
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized, display_name, password_hash)
         VALUES('b02_registration@tor-ci.example','B02 Author','$argon2id$test')
         ON CONFLICT(email_normalized) DO UPDATE SET display_name=EXCLUDED.display_name
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let author = PgAuthoring::new(pool.clone());
    let key = "r".repeat(43);
    let unique = format!(
        "https://original.example/book/{user}-{}",
        std::process::id()
    );
    let identity = source_identity(&unique, user, &key).unwrap();
    let title = format!("С019 регистрация {user} {}", std::process::id());
    let book = new_book(&identity, "ru", &title, &key).unwrap();
    let book = with_registration_metadata(
        book,
        RegistrationFields {
            source_url: &unique,
            original_title: "",
            original_language: "zh",
            release_year: "2024",
            project_status: "ongoing",
            catalog_section: "novels/chinese",
            alt_titles: ["Псевдоним С019", "", ""],
        },
    )
    .unwrap();
    let book_id = author.create_owned_book(user, &book).await.unwrap();
    assert_eq!(
        author.create_owned_book(user, &book).await.unwrap(),
        book_id
    );
    let row = sqlx::query(
        "SELECT source_url, original_language, release_year, project_status, catalog_section,
                alt_titles, visibility FROM books WHERE id=$1",
    )
    .bind(book_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(row.get::<String, _>("source_url"), unique);
    assert_eq!(row.get::<String, _>("original_language"), "zh");
    assert_eq!(row.get::<Option<i32>, _>("release_year"), Some(2024));
    assert_eq!(row.get::<String, _>("project_status"), "ongoing");
    assert_eq!(row.get::<String, _>("catalog_section"), "novels/chinese");
    assert_eq!(
        row.get::<Vec<String>, _>("alt_titles"),
        vec!["Псевдоним С019"]
    );
    assert_eq!(row.get::<String, _>("visibility"), "draft");
    let duplicate_key = "s".repeat(43);
    let duplicate = new_book(
        &source_identity(&unique, user, &duplicate_key).unwrap(),
        "ru",
        &format!("Другой заголовок {user}"),
        &duplicate_key,
    )
    .unwrap();
    assert_eq!(
        author.create_owned_book(user, &duplicate).await,
        Err(AuthorError::Conflict),
        "the same source work and target language cannot be registered twice"
    );
    let another_key = "t".repeat(43);
    let second = new_book(
        &source_identity("", user, &another_key).unwrap(),
        "ru",
        &title.replace("С019", "с019"),
        &another_key,
    )
    .unwrap();
    assert_eq!(
        author.create_owned_book(user, &second).await,
        Err(AuthorError::Conflict),
        "exact normalized title alias cannot be claimed twice"
    );
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn b_02_legacy_book_titles_block_new_registration_without_rewriting_old_rows() {
    use tor_books::services::book_registration::normalized_title;

    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.ends_with("/tor_ci"), "Never run on production");
    let pool = PgPool::connect(&url).await.expect("PG connect");
    let marker = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let owner: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized, display_name, password_hash)
         VALUES ($1, 'S019 legacy owner', '$argon2id$test') RETURNING id",
    )
    .bind(format!("b02-old-{marker}@example.test"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let author = PgAuthoring::new(pool.clone());

    let old_title = format!("Ёж — и кот {marker}");
    let old_id: i64 = sqlx::query_scalar(
        "INSERT INTO books (source_identity, target_language, title, visibility, owner_user_id)
         VALUES ($1, 'ru', $2, 'draft', $3) RETURNING id",
    )
    .bind(format!("legacy:before-s019:{marker}"))
    .bind(&old_title)
    .bind(owner)
    .fetch_one(&pool)
    .await
    .unwrap();
    let old_claims: i64 =
        sqlx::query_scalar("SELECT count(*) FROM book_registration_titles WHERE book_id=$1")
            .bind(old_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(old_claims, 0, "historical book has no registration claims");

    for title in [&old_title, "Ёж — и кот", "中文 — 作品", "Test... Book"] {
        let sql_key: String = sqlx::query_scalar("SELECT book_registration_legacy_title_key($1)")
            .bind(title)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(
            sql_key,
            normalized_title(title),
            "PG / Rust title-key parity"
        );
    }

    let key = "l".repeat(43);
    let collision = new_book(
        &format!("manual:{owner}:{key}"),
        "ru",
        &format!("ЕЖ, И КОТ {marker}"),
        &key,
    )
    .unwrap();
    assert_eq!(
        author.create_owned_book(owner, &collision).await,
        Err(AuthorError::Conflict),
        "legacy private drafts must also block duplicates"
    );
    let command_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM book_create_commands WHERE user_id=$1 AND command_key=$2",
    )
    .bind(owner)
    .bind(&key)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        command_rows, 0,
        "rejected create must roll back its command"
    );

    let old_still_draft: String = sqlx::query_scalar("SELECT visibility FROM books WHERE id=$1")
        .bind(old_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(old_still_draft, "draft", "never rewrite historical data");

    let en_key = "m".repeat(43);
    let other_language = new_book(
        &format!("manual:{owner}:{en_key}"),
        "en",
        &old_title,
        &en_key,
    )
    .unwrap();
    assert!(
        author
            .create_owned_book(owner, &other_language)
            .await
            .is_ok(),
        "a different target language remains a different edition"
    );

    let deleted_title = format!("Исторически удалена {marker}");
    sqlx::query(
        "INSERT INTO books(source_identity, target_language, title, is_deleted)
         VALUES($1, 'ru', $2, TRUE)",
    )
    .bind(format!("legacy:deleted:{marker}"))
    .bind(&deleted_title)
    .execute(&pool)
    .await
    .unwrap();
    let deleted_key = "n".repeat(43);
    let replacement = new_book(
        &format!("manual:{owner}:{deleted_key}"),
        "ru",
        &deleted_title,
        &deleted_key,
    )
    .unwrap();
    assert!(
        author.create_owned_book(owner, &replacement).await.is_ok(),
        "deleted legacy records must not block new registration"
    );
    pool.close().await;
}

// S019 aliases are part of the existing mandatory authoring PostgreSQL suite.
#[path = "registration_source_alias_pg.rs"]
mod registration_source_alias_pg;

#[path = "registration_links_pg.rs"]
mod registration_links_pg;

#[path = "title_suggestions_pg.rs"]
mod title_suggestions_pg;

#[path = "registration_sources_edit_pg.rs"]
mod registration_sources_edit_pg;

#[path = "project_status_pg.rs"]
mod project_status_pg;

#[path = "book_titles_pg.rs"]
mod book_titles_pg;

#[path = "book_delayed_schedule_pg.rs"]
mod book_delayed_schedule_pg;
#[path = "book_related_pg.rs"]
mod book_related_pg;

#[path = "book_description_pg.rs"]
mod book_description_pg;
#[path = "book_slot_frontier_pg.rs"]
mod book_slot_frontier_pg;
#[path = "book_slot_occurrences_pg.rs"]
mod book_slot_occurrences_pg;
#[path = "book_slot_release_pg.rs"]
mod book_slot_release_pg;

#[path = "origin_metadata_pg.rs"]
mod origin_metadata_pg;

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn b_auto_number_serializes_free_delayed_and_paid_writers() {
    use tor_books::{
        repositories::paid_storage::PgPaidStorage,
        services::authoring::{save_chapter, SaveChapterRequest},
    };
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.ends_with("/tor_ci"), "Never run on production");
    let pool = PgPool::connect(&url).await.expect("PG connect");
    let author = PgAuthoring::new(pool.clone());
    let owner: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES('b-auto-number@tor-ci.example','Auto author','$argon2id$test')
         ON CONFLICT(email_normalized) DO UPDATE SET display_name=EXCLUDED.display_name
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let book = new_book(
        &format!("tor-ci:chapter-number:{owner}:{nonce}"),
        "ru",
        "Автонумерация",
        &"a".repeat(43),
    )
    .unwrap();
    let book_id = author.create_owned_book(owner, &book).await.unwrap();
    let make = |title: &str, key: &str, access: &str, price_amount: i64| {
        save_chapter(SaveChapterRequest {
            book_id: book_id as u64,
            chapter_id: None,
            number: 0,
            expected_revision: 0,
            title,
            body: "New chapter content",
            access,
            price_amount,
            command_key: key,
        })
        .unwrap()
    };
    let first = make("First", &"b".repeat(43), "free", 0);
    let saved = author.create_free_chapter(owner, &first).await.unwrap();
    assert_eq!(
        author.create_free_chapter(owner, &first).await.unwrap(),
        saved
    );
    let second = make("Second", &"c".repeat(43), "free", 0);
    let third = make("Third", &"d".repeat(43), "free", 0);
    let (second_out, third_out) = tokio::join!(
        author.create_free_chapter(owner, &second),
        author.create_free_chapter(owner, &third)
    );
    assert_ne!(
        second_out.unwrap().chapter_id,
        third_out.unwrap().chapter_id
    );
    author.release_book(owner, book_id).await.unwrap();
    let published = make("Published", &"e".repeat(43), "free", 0);
    author
        .create_published_free_chapter(owner, &published)
        .await
        .unwrap();
    let delayed = make("Delayed", &"f".repeat(43), "free", 0);
    author
        .create_pending_free_chapter(owner, &delayed)
        .await
        .unwrap();
    let paid = make("Paid", &"g".repeat(43), "paid", 175);
    PgPaidStorage::new(pool.clone())
        .prepare_new_paid_chapter(owner, &paid)
        .await
        .unwrap();
    let assigned: Vec<i32> =
        sqlx::query_scalar("SELECT chapter_no FROM chapters WHERE book_id=$1 ORDER BY chapter_no")
            .bind(book_id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(assigned, vec![1, 2, 3, 4, 5, 6]);
    pool.close().await;
}
