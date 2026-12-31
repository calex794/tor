//! Review activation must preserve working drafts and first-release identity.
use super::*;

pub(super) async fn approved_book_with_prepared_and_staged_chapters(
    app: &Router,
    pool: &sqlx::PgPool,
    url: &str,
    admin: i64,
    admin_cookie: &str,
    nonce: u128,
    body: &str,
) {
    let queue_path = "/moderation/books/registrations";
    // The owner with a live administrator role can review their own registration.
    // Use a separate Book so the independent-reviewer assertions remain intact.
    let own_book: i64 = pg(
        url,
        &format!(
            "INSERT INTO books
             (source_identity,target_language,title,visibility,visibility_status,
              registration_requires_review,owner_user_id,access_level)
             VALUES('ci:mod-reg-own:{nonce}','ru','Admin own book',
                    'draft','pending_moderation',true,{admin},'basic')
             RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let chapter = save_chapter(SaveChapterRequest {
        book_id: own_book as u64,
        chapter_id: None,
        number: 1,
        expected_revision: 0,
        title: "До регистрации",
        body: "Текст, сохранённый до одобрения.",
        access: "free",
        price_amount: 0,
        command_key: &"k".repeat(43),
    })
    .unwrap();
    let saved = PgAuthoring::new(pool.clone())
        .create_free_chapter(admin, &chapter)
        .await
        .unwrap();
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT count(*) FROM chapter_first_release_events WHERE chapter_id={}",
                saved.chapter_id
            )
        ),
        "0"
    );
    let delayed = save_chapter(SaveChapterRequest {
        book_id: own_book as u64,
        chapter_id: None,
        number: 2,
        expected_revision: 0,
        title: "В отложке",
        body: "Не выпускать при одобрении.",
        access: "free",
        price_amount: 0,
        command_key: &"m".repeat(43),
    })
    .unwrap();
    let authoring = PgAuthoring::new(pool.clone());
    let staged = authoring
        .create_pending_free_chapter(admin, &delayed)
        .await
        .unwrap();
    assert!(authoring
        .owned_unpublished_free_chapter(admin, own_book, staged.chapter_id)
        .await
        .unwrap()
        .is_some());
    let edit = save_chapter(SaveChapterRequest {
        book_id: own_book as u64,
        chapter_id: Some(staged.chapter_id as u64),
        number: 2,
        expected_revision: staged.revision,
        title: "В отложке",
        body: "Изменённый отложенный текст.",
        access: "free",
        price_amount: 0,
        command_key: &"n".repeat(43),
    })
    .unwrap();
    let edited = authoring
        .edit_unpublished_free_chapter(admin, &edit)
        .await
        .unwrap();
    assert!(authoring
        .release_pending_free_chapter(
            admin,
            own_book,
            staged.chapter_id,
            edited.revision,
            edited.version_id,
        )
        .await
        .is_err());
    let own_path = format!("/moderation/books/{own_book}/registration");
    let own_page = html(
        request(
            app,
            "GET",
            &format!("{queue_path}?q={own_book}"),
            admin_cookie,
            ORIGIN,
            "",
        )
        .await,
    )
    .await;
    assert!(own_page.contains(&format!("action=\"{own_path}\"")));
    assert!(!own_page.contains("Заявку должен рассмотреть другой модератор"));
    assert_eq!(
        request(
            app,
            "POST",
            &own_path,
            admin_cookie,
            ORIGIN,
            &format!("{body}&confirmed=yes"),
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT reviewer_user_id || ':' || outcome FROM book_registration_decisions WHERE book_id={own_book}"
            )
        ),
        format!("{admin}:approved")
    );
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT count(*) FROM chapter_first_release_events WHERE chapter_id={}",
                saved.chapter_id
            )
        ),
        "1"
    );
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT count(*) FROM outbox_events WHERE dedupe_key='chapter-published:{}:{}'",
                saved.chapter_id, saved.version_id
            )
        ),
        "1"
    );
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT c.visibility || ':' || d.version_id FROM chapters c
                 JOIN chapter_working_drafts d ON d.chapter_id=c.id WHERE c.id={}",
                staged.chapter_id
            )
        ),
        format!("draft:{}", edited.version_id)
    );
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT count(*) FROM chapter_first_release_events WHERE chapter_id={}",
                staged.chapter_id
            )
        ),
        "0"
    );
    assert_eq!(
        request(
            app,
            "GET",
            &format!("/reader/{}", staged.chapter_id),
            "",
            ORIGIN,
            "",
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
}
