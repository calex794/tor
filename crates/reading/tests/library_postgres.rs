//! C-08/S007: isolated PostgreSQL bookmarks, owner privacy and bounded keyset.
#[path = "library_postgres/archive_toc.rs"]
mod archive_toc;
use std::collections::HashSet;
use tor_reading::{
    repositories::{PgLibrary, PgReader},
    services::{library::LibraryError, PublicReadingRepository},
};

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL on disposable tor_ci database"]
async fn c_08_bookmarks_are_private_bounded_and_never_grant_paid_text() {
    let url = std::env::var("TEST_DATABASE_URL").expect("test database");
    assert!(url.ends_with("/tor_ci"), "never touch production data");
    let pool = sqlx::PgPool::connect(&url).await.expect("tor_app");
    let bookmarks = PgLibrary::new(pool.clone());
    let reader = PgReader::new(pool.clone());
    sqlx::query(
        "INSERT INTO users (id,email_normalized,display_name,password_hash) \
         OVERRIDING SYSTEM VALUE VALUES \
         (92001,'c08-1@example.invalid','Reader A','$argon2id$test'), \
         (92002,'c08-2@example.invalid','Reader B','$argon2id$test')",
    )
    .execute(&pool)
    .await
    .unwrap();

    assert_eq!(
        bookmarks.add_book(92001, 2).await,
        Err(LibraryError::NotFound)
    );
    assert_eq!(
        bookmarks.add_book(92001, 3).await,
        Err(LibraryError::NotFound)
    );
    bookmarks.add_book(92001, 1).await.unwrap();
    bookmarks.add_book(92001, 1).await.unwrap();
    let own = bookmarks.list_books(92001, 30, None).await.unwrap();
    assert_eq!(own.items.len(), 1, "a replay must not duplicate a bookmark");
    assert_eq!(own.items[0].book_id, 1);
    assert!(bookmarks
        .list_books(92002, 30, None)
        .await
        .unwrap()
        .items
        .is_empty());
    assert!(
        reader.public_chapter(103).await.unwrap().is_none(),
        "bookmark != paid right"
    );

    sqlx::query(
        "INSERT INTO books(id,source_identity,target_language,title,visibility,access_level) \
         SELECT n, 'ci:c08:' || n, 'ru', 'Длинный список ' || n, 'public', 'basic' \
         FROM generate_series(92010, 92114) AS n",
    )
    .execute(&pool)
    .await
    .unwrap();
    // A large, real bookmark page must never scan another reader's row.
    sqlx::query(
        "INSERT INTO reader_library_items(user_id,book_id) \
         SELECT 92001, n FROM generate_series(92010, 92114) AS n",
    )
    .execute(&pool)
    .await
    .unwrap();
    bookmarks.add_book(92002, 92010).await.unwrap();
    let mut after = None;
    let mut seen = HashSet::new();
    let mut pages = 0;
    loop {
        let page = bookmarks.list_books(92001, 30, after).await.unwrap();
        pages += 1;
        assert!(page.items.len() <= 30);
        for item in &page.items {
            assert!(seen.insert(item.book_id), "duplicate item across pages");
        }
        after = page.next_cursor;
        if after.is_none() {
            break;
        }
        assert!(pages <= 5, "cursor did not terminate");
    }
    assert_eq!(pages, 4);
    assert_eq!(seen.len(), 106);
    // Filter the full actor shelf before the keyset, not its first 30 rows.
    use tor_reading::services::library::shelf::{ShelfFilter, ShelfPreference, ShelfState};
    let term = ShelfFilter::parse(Some("Длинный список 9201"), None, None).unwrap();
    let first = bookmarks
        .list_shelf(92001, None, 3, None, &term)
        .await
        .unwrap();
    assert_eq!(first.books.items.len(), 3);
    assert!(first.books.next_cursor.is_some());
    let mut matched = HashSet::new();
    let mut cursor = None;
    loop {
        let page = bookmarks
            .list_shelf(92001, None, 3, cursor, &term)
            .await
            .unwrap();
        for book in &page.books.items {
            assert!(matched.insert(book.book_id));
            assert_eq!(page.preferences[&book.book_id], ShelfPreference::default());
        }
        cursor = page.books.next_cursor;
        if cursor.is_none() {
            break;
        }
        assert!(matched.len() <= 10);
    }
    assert_eq!(matched, (92010_i64..=92019).collect());
    let by_title = term
        .clone()
        .with_options(Some("basic"), Some("title"))
        .unwrap();
    let mut ordered = Vec::new();
    let mut cursor = None;
    loop {
        let page = bookmarks
            .list_shelf(92001, None, 3, cursor, &by_title)
            .await
            .unwrap();
        ordered.extend(page.books.items.iter().map(|book| book.book_id));
        cursor = page.books.next_cursor;
        if cursor.is_none() {
            break;
        }
        assert!(ordered.len() <= 10);
    }
    assert_eq!(ordered, (92010_i64..=92019).collect::<Vec<_>>());
    let oldest = term.clone().with_options(None, Some("oldest")).unwrap();
    let first = bookmarks
        .list_shelf(92001, None, 3, None, &oldest)
        .await
        .unwrap();
    let second = bookmarks
        .list_shelf(92001, None, 3, first.books.next_cursor, &oldest)
        .await
        .unwrap();
    assert!(first.books.items[2].cursor_id < second.books.items[0].cursor_id);
    let by_position = term.with_options(None, Some("position")).unwrap();
    let first = bookmarks
        .list_shelf(92001, None, 3, None, &by_position)
        .await
        .unwrap();
    let second = bookmarks
        .list_shelf(92001, None, 3, first.books.next_cursor, &by_position)
        .await
        .unwrap();
    assert!(first.books.items[2].cursor_id > second.books.items[0].cursor_id);
    let digest = [23_u8; 32];
    sqlx::query("INSERT INTO sessions(token_hash,user_id,expires_at) VALUES($1,92001,now()+interval '1 hour')")
        .bind(digest.as_slice())
        .execute(&pool)
        .await
        .unwrap();
    let progress = bookmarks
        .shelf_progress(92001, &digest, &[1, 92010])
        .await
        .unwrap();
    assert_eq!(progress[&92010].published, 0);
    assert_eq!(progress[&92010].completed, 0);
    assert!(progress[&1].published > 0);
    let backlog = bookmarks.home_unread_chapters(92001, &digest).await.unwrap();
    assert_eq!(backlog, Some(progress[&1].published - progress[&1].completed));
    assert_eq!(bookmarks.home_unread_chapters(92002, &digest).await.unwrap(), None);
    assert!(bookmarks
        .shelf_progress(92002, &digest, &[92010])
        .await
        .unwrap()
        .is_empty());
    // History records first completion facts, not shelf labels or purchases.
    let chapter: i64 = sqlx::query_scalar(
        "INSERT INTO reader_chapter_completions
         (user_id,book_id,chapter_id,first_version_id,source_event_id)
         SELECT 92001,c.book_id,c.id,p.version_id,gen_random_uuid()
         FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id
         WHERE c.book_id=1 AND c.visibility='public' AND NOT c.admin_hold AND NOT c.is_deleted
           AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
         ORDER BY c.id LIMIT 1 RETURNING chapter_id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        bookmarks.home_unread_chapters(92001, &digest).await.unwrap(),
        backlog.map(|count| count - 1)
    );
    let history = bookmarks
        .reading_history(92001, &digest, None)
        .await
        .unwrap();
    assert_eq!(history.items.len(), 1);
    assert_eq!(history.items[0].chapter_id, chapter);
    let all = bookmarks
        .all_library_books(92001, &digest, None)
        .await
        .unwrap();
    assert_eq!(all.items.len(), 30);
    assert!(all.next_before.is_some());
    let mut ids = HashSet::new();
    let mut cursor = None;
    loop {
        let page = bookmarks
            .all_library_books(92001, &digest, cursor)
            .await
            .unwrap();
        for item in &page.items {
            assert!(ids.insert(item.book_id));
            assert!(item.saved);
            if item.book_id == 1 {
                assert!(item.completed);
            }
        }
        cursor = page.next_before;
        if cursor.is_none() {
            break;
        }
        assert!(ids.len() <= 106);
    }
    assert_eq!(ids.len(), 106);
    assert!(bookmarks
        .all_library_books(92002, &digest, None)
        .await
        .unwrap()
        .items
        .is_empty());
    assert!(bookmarks
        .reading_history(92002, &digest, None)
        .await
        .unwrap()
        .items
        .is_empty());
    assert!(bookmarks
        .reading_history(92001, &digest, Some(chapter))
        .await
        .unwrap()
        .items
        .is_empty());
    // Percent/underscore are literal, not SQL wildcard patterns.
    let literal = ShelfFilter::parse(Some("Длинный список %_"), None, None).unwrap();
    assert!(bookmarks
        .list_shelf(92001, None, 30, None, &literal)
        .await
        .unwrap()
        .books
        .items
        .is_empty());
    let digest = [9_u8; 32];
    assert_eq!(
        bookmarks
            .set_shelf_preference(
                92001,
                &digest,
                92010,
                ShelfPreference {
                    state: Some(ShelfState::Paused),
                    favorite: true,
                },
            )
            .await,
        Err(LibraryError::NotFound),
        "a forged or revoked session must not mutate preferences"
    );
    assert!(bookmarks
        .list_books(92001, 100, None)
        .await
        .unwrap()
        .items
        .iter()
        .any(|book| book.book_id == 92114));
    sqlx::query("UPDATE books SET visibility_status='hidden' WHERE id=92114")
        .execute(&pool)
        .await
        .unwrap();
    assert!(!bookmarks
        .list_books(92001, 100, None)
        .await
        .unwrap()
        .items
        .iter()
        .any(|book| book.book_id == 92114));
    assert_eq!(
        bookmarks.add_book(92002, 92114).await,
        Err(LibraryError::NotFound)
    );
    sqlx::query("UPDATE books SET visibility_status='active' WHERE id=92114")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        bookmarks.list_books(92001, 0, None).await.err(),
        Some(LibraryError::Invalid)
    );
    assert_eq!(
        bookmarks.list_books(92001, 101, None).await.err(),
        Some(LibraryError::Invalid)
    );

    // Removing A's copy must not remove B's independently saved copy.
    // Check while visible: a moderation hold would otherwise mask deletion.
    bookmarks.remove_book(92001, 92010).await.unwrap();
    let other = bookmarks.list_books(92002, 30, None).await.unwrap();
    assert_eq!(other.items.len(), 1);
    assert_eq!(other.items[0].book_id, 92010);
    bookmarks.add_book(92001, 92010).await.unwrap();

    // A book withdrawn from publication must disappear even if saved.
    sqlx::query("UPDATE books SET admin_hold = true WHERE id = 92010")
        .execute(&pool)
        .await
        .unwrap();
    let page = bookmarks.list_books(92001, 100, None).await.unwrap();
    assert!(!page.items.iter().any(|book| book.book_id == 92010));
    bookmarks.remove_book(92001, 92010).await.unwrap();
    bookmarks.remove_book(92001, 92010).await.unwrap();
    let other = bookmarks.list_books(92002, 30, None).await.unwrap();
    assert!(!other.items.iter().any(|book| book.book_id == 92010));
    bookmarks.remove_book(92001, 1).await.unwrap();
    assert!(!bookmarks
        .list_books(92001, 100, None)
        .await
        .unwrap()
        .items
        .iter()
        .any(|book| book.book_id == 1));

    sqlx::query("DELETE FROM users WHERE id IN (92001,92002)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM books WHERE id BETWEEN 92010 AND 92114")
        .execute(&pool)
        .await
        .unwrap();
}
