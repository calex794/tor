use super::user_session;
use sqlx::PgPool;
use tor_books::{
    repositories::postgres::{ChapterDisplayMove, PgAuthoring},
    services::authoring::{new_book, save_chapter, AuthorError, SaveChapterRequest},
};

async fn add(repo: &PgAuthoring, actor: i64, book: i64, number: i32, key: char) -> i64 {
    let title = format!("Chapter {number}");
    let command_key: String = std::iter::repeat_n(key, 43).collect();
    let request = save_chapter(SaveChapterRequest {
        book_id: book as u64,
        chapter_id: None,
        number,
        expected_revision: 0,
        title: &title,
        body: "Original text and original source",
        access: "free",
        price_amount: 0,
        command_key: &command_key,
    })
    .unwrap();
    repo.create_free_chapter(actor, &request)
        .await
        .unwrap()
        .chapter_id
}

async fn exact_content(pool: &PgPool, book: i64) -> (Vec<String>, Vec<String>) {
    let chapters = sqlx::query_scalar(
        "SELECT (to_jsonb(c)-'display_order_key')::text
         FROM chapters c WHERE c.book_id=$1 ORDER BY c.id",
    )
    .bind(book)
    .fetch_all(pool)
    .await
    .unwrap();
    let versions = sqlx::query_scalar(
        "SELECT to_jsonb(v)::text FROM chapter_versions v
         JOIN chapters c ON c.id=v.chapter_id
         WHERE c.book_id=$1 ORDER BY v.id",
    )
    .bind(book)
    .fetch_all(pool)
    .await
    .unwrap();
    (chapters, versions)
}

async fn ordered(pool: &PgPool, book: i64) -> Vec<i32> {
    sqlx::query_scalar(
        "SELECT chapter_no FROM chapters WHERE book_id=$1
         ORDER BY COALESCE(display_order_key, chapter_no::BIGINT * 4294967296),id",
    )
    .bind(book)
    .fetch_all(pool)
    .await
    .unwrap()
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn b12_display_move_is_owner_bound_atomic_and_preserves_canonical_rows() {
    let url = std::env::var("TEST_DATABASE_URL").expect("PG CI URL");
    assert!(url.ends_with("/tor_ci") && url.contains("127.0.0.1:5432"));
    let pool = PgPool::connect(&url).await.unwrap();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let (owner, digest) = user_session(&pool, "order-owner", stamp).await;
    let (other, other_digest) = user_session(&pool, "order-other", stamp).await;
    let repo = PgAuthoring::new(pool.clone());
    let request = new_book(
        &format!("enot-order:{stamp}"),
        "ru",
        &format!("ENOT display order {stamp}"),
        &"o".repeat(43),
    )
    .unwrap();
    let book = repo.create_owned_book(owner, &request).await.unwrap();
    sqlx::query("INSERT INTO book_members(book_id,user_id,role) VALUES($1,$2,'translator')")
        .bind(book)
        .bind(other)
        .execute(&pool)
        .await
        .unwrap();
    let one = add(&repo, owner, book, 1, 'a').await;
    add(&repo, owner, book, 4, 'b').await;
    let eight = add(&repo, owner, book, 8, 'c').await;
    let saved = exact_content(&pool, book).await;
    assert!(!saved.1.is_empty());
    assert_eq!(ordered(&pool, book).await, [1, 4, 8]);

    let selection = ChapterDisplayMove {
        chapter_id: eight,
        before_chapter_id: Some(one),
    };
    assert_eq!(
        repo.preview_owned_chapter_display_move(other, book, selection)
            .await,
        Err(AuthorError::Missing)
    );
    let preview = repo
        .preview_owned_chapter_display_move(owner, book, selection)
        .await
        .unwrap();
    assert_eq!(preview.revision, 0);
    assert_eq!(
        repo.apply_owned_chapter_display_move(owner, &other_digest, preview)
            .await,
        Err(AuthorError::Forbidden)
    );
    assert_eq!(
        repo.apply_owned_chapter_display_move(other, &other_digest, preview)
            .await,
        Err(AuthorError::Missing)
    );
    let (left, right) = tokio::join!(
        repo.apply_owned_chapter_display_move(owner, &digest, preview),
        repo.apply_owned_chapter_display_move(owner, &digest, preview),
    );
    assert!(matches!(
        (left, right),
        (Ok(1), Err(AuthorError::Conflict)) | (Err(AuthorError::Conflict), Ok(1))
    ));
    assert_eq!(ordered(&pool, book).await, [8, 1, 4]);
    assert_eq!(exact_content(&pool, book).await, saved);

    let noop = repo
        .preview_owned_chapter_display_move(owner, book, selection)
        .await
        .unwrap();
    assert_eq!(noop.current_key, noop.next_key);
    assert_eq!(
        repo.apply_owned_chapter_display_move(owner, &digest, noop)
            .await,
        Ok(1)
    );
    let audit: Vec<(i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT revision,chapter_id,old_key,new_key
         FROM book_chapter_display_order_audit WHERE book_id=$1 ORDER BY revision",
    )
    .bind(book)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(audit, [(1, eight, preview.current_key, preview.next_key)]);

    assert_eq!(
        repo.next_owned_chapter_number(owner, book).await.unwrap(),
        9
    );
    add(&repo, owner, book, 9, 'd').await;
    assert_eq!(ordered(&pool, book).await, [8, 1, 4, 9]);
}
