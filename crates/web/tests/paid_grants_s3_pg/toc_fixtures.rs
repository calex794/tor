//! Synthetic mixed-reader chapters for isolated PostgreSQL/MinIO UI tests.
//! These fixtures never touch a production database or author content.
use super::{pg, scalar};

pub(super) fn create_mixed_toc_fixtures(url: &str, book: i64) -> (i64, i64, i64) {
    // Mirror B's public reading conditions for the combined chapter menu:
    // free public text, visible locked metadata and no draft/unreleased rows.
    let free_chapter = scalar(
        url,
        &format!(
            "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level) \
             VALUES({book},3,'Бесплатная <img src=x onerror=window.__xss=true>','public','free') RETURNING id"
        ),
    );
    let free_version = scalar(
        url,
        &format!(
            "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown) \
             VALUES({free_chapter},1,'Real public free content') RETURNING id"
        ),
    );
    pg(
        url,
        &format!(
            "INSERT INTO chapter_publications(chapter_id,version_id) \
             VALUES({free_chapter},{free_version})"
        ),
    );
    let locked_chapter = scalar(
        url,
        &format!(
            "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount) \
             VALUES({book},4,'Закрытая редакция <svg onload=alert(1)>','public','paid',175) RETURNING id"
        ),
    );
    let locked_version = scalar(
        url,
        &format!(
            "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown) \
             VALUES({locked_chapter},1,'Unpurchased body never in TOC') RETURNING id"
        ),
    );
    pg(
        url,
        &format!(
            "INSERT INTO chapter_publications(chapter_id,version_id) \
             VALUES({locked_chapter},{locked_version})"
        ),
    );
    let draft_chapter = scalar(
        url,
        &format!(
            "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level) \
             VALUES({book},5,'SECRET_DRAFT_CHAPTER','draft','free') RETURNING id"
        ),
    );
    let draft_version = scalar(
        url,
        &format!(
            "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown) \
             VALUES({draft_chapter},1,'Private draft body') RETURNING id"
        ),
    );
    pg(
        url,
        &format!(
            "INSERT INTO chapter_publications(chapter_id,version_id) \
             VALUES({draft_chapter},{draft_version})"
        ),
    );
    let not_released = scalar(
        url,
        &format!(
            "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,reader_released_at) \
             VALUES({book},6,'SECRET_FUTURE_CHAPTER','public','free',now()+interval '3 days') RETURNING id"
        ),
    );
    let future_version = scalar(
        url,
        &format!(
            "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown) \
             VALUES({not_released},1,'Future body') RETURNING id"
        ),
    );
    pg(
        url,
        &format!(
            "INSERT INTO chapter_publications(chapter_id,version_id) \
             VALUES({not_released},{future_version})"
        ),
    );
    (free_chapter, locked_chapter, draft_chapter)
}

pub(super) async fn assert_history_across_move(
    app: &axum::Router,
    accounts: &tor_accounts::repositories::PgAccounts,
    session: (&str, &str, &str),
    ids: (i64, i64, i64, i64),
    chapters: (i64, i64, i64),
) {
    use super::{decode, html_body, paid_page, post_grant, private_get, ORIGIN};
    use axum::http::StatusCode;
    use tor_accounts::services::security::session_token_digest;
    use tor_books::repositories::postgres::{ChapterDisplayMove, PgAuthoring};

    let (author_cookie, buyer_cookie, csrf) = session;
    let (author, book, purchase, historical) = ids;
    let (paid, free, locked) = chapters;
    let digest = session_token_digest(author_cookie);
    let repository = PgAuthoring::new(accounts.pool().clone());
    let preview = repository
        .preview_owned_chapter_display_move(
            author,
            book,
            ChapterDisplayMove {
                chapter_id: free,
                before_chapter_id: Some(paid),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        repository
            .apply_owned_chapter_display_move(author, &digest, preview)
            .await,
        Ok(1)
    );
    let response = paid_page(app, paid, purchase, buyer_cookie).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = html_body(response).await;
    assert!(html.contains(&format!(
        "data-paid-nav-prev rel=\"prev\" href=\"/reader/{free}\""
    )));
    assert!(html.contains("data-toc-state=\"current\""));
    assert!(html.contains("data-toc-revision=\"1\""));
    assert!(!html.contains(&format!("href=\"/reader/{locked}\"")));
    assert!(!html.contains("SECRET_DRAFT_CHAPTER"));

    let base = format!("/api/v1/reader/chapters/{paid}/toc/window?purchase_id={purchase}");
    let stale = format!("{base}&before=1.{paid}");
    assert_eq!(
        private_get(app, &stale, Some(buyer_cookie)).await.status(),
        StatusCode::CONFLICT
    );
    let current = format!("{base}&before=1:1.{paid}");
    let page = private_get(app, &current, Some(buyer_cookie)).await;
    assert_eq!(page.status(), StatusCode::OK);
    let items = decode(page).await;
    assert_eq!(items["items"][0]["chapter_id"], free.to_string());
    assert_eq!(items["items"][0]["access_level"], "free");

    let grant = post_grant(app, paid, Some(buyer_cookie), Some(csrf), ORIGIN, "{}").await;
    assert_eq!(grant.status(), StatusCode::OK);
    let grant = decode(grant).await;
    assert_eq!(grant["version_id"], historical.to_string());
    assert!(!grant.to_string().contains("New V2, not purchased"));

    // Restore only the relative display order for the remaining paid-reader fixture.
    let restore = repository
        .preview_owned_chapter_display_move(
            author,
            book,
            ChapterDisplayMove {
                chapter_id: free,
                before_chapter_id: Some(locked),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        repository
            .apply_owned_chapter_display_move(author, &digest, restore)
            .await,
        Ok(2)
    );
}
