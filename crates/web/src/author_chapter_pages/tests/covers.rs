use super::*;

#[test]
fn uploaded_cover_form_requires_csrf_and_never_claims_published_before_done() {
    let book = OwnedBook {
        id: 42,
        title: "Книга".to_owned(),
    };
    let disabled = detail(&book, false, &[], "secret").0;
    assert!(!disabled.contains("enctype=\"multipart/form-data\""));
    let waiting = detail_with_covers(&book, false, &[], "secret", true, false).0;
    assert!(waiting.contains("href=\"/me/books/42/settings/covers\""));
    assert!(!waiting.contains("enctype=\"multipart/form-data\""));
    assert!(!waiting.contains("Управлять обложкой"));
    assert!(!waiting.contains("aria-label=\"Обложки книги\""));
    assert_eq!(
        waiting
            .matches("href=\"/me/books/42/settings/covers\"")
            .count(),
        2
    );
    assert!(waiting.contains(
        r#"class="owner-cover-action" href="/me/books/42/settings/covers" aria-label="Добавить обложку книги «Книга»""#
    ));
    assert!(waiting.contains("<small>Добавить обложку</small>"));
    assert!(!disabled.contains("owner-cover-action"));
    let existing = detail_with_covers(&book, true, &[], "secret", true, true).0;
    assert!(existing.contains(
        r#"class="owner-cover-action" href="/me/books/42/settings/covers" aria-label="Изменить обложку книги «Книга»""#
    ));
    assert!(existing.contains("src=\"/covers/42/main.webp\""));
    assert!(!disabled.contains("/me/books/42/settings/covers"));
    let settings = cover_settings(&book, "secret", Some("pending"), false).0;
    assert!(settings.contains("action=\"/me/books/42/cover\""));
    assert!(settings.contains("name=\"csrf_token\" value=\"secret\""));
    assert!(settings.contains("book-cover-picker__frame"));
    assert!(settings.contains("data-cover-picker-input"));
    assert!(settings.contains("bp-cover-info"));
    assert!(settings.contains("Новая обложка"));
    assert!(settings.contains("Отправить на модерацию"));
    assert!(settings.contains("type=\"reset\""));
    assert!(settings.contains("Обложка ожидает обработки."));
    assert!(!settings.contains("/covers/42/main.webp"));
    let ready = cover_settings(&book, "secret", Some("done"), true).0;
    assert!(ready.contains("ожидает модератора"));
    let approved = cover_settings(&book, "secret", Some("moderation_approved"), true).0;
    assert!(approved.contains("Обложка одобрена модератором."));
    let rejected = cover_settings(&book, "secret", Some("moderation_rejected"), true).0;
    assert!(rejected.contains("Модератор отклонил обложку."));
    assert!(rejected.contains("src=\"/covers/42/main.webp\""));
    assert!(ready.contains("src=\"/covers/42/main.webp\""));
    assert!(ready.contains("Текущая обложка доступна читателям."));
    assert!(ready.contains("ожидает модератора"));
}

#[test]
fn cover_settings_uses_owner_navigation_without_weakening_upload_guards() {
    let book = OwnedBook {
        id: 42,
        title: "<script>cover</script>".into(),
    };
    let page = cover_settings(&book, "<csrf>", Some("pending"), false).0;
    assert!(page.contains("class=\"account-sidebar\""));
    assert!(page.contains("href=\"/me/books\" aria-current=\"location\""));
    assert!(!page.contains("<!--ACCOUNT_NAVIGATION-->"));
    assert!(page.contains("class=\"account-main\""));
    assert!(page.contains(r#"<h1 class="ui-page-header__title">Свойства книги</h1>"#));
    assert!(page.contains(r#"href="/me/books/42">К книге</a>"#));
    assert!(!page.contains("author-covers-page__breadcrumbs"));
    assert!(page.contains("class=\"bp-index\""));
    assert!(page.contains("aria-current=\"page\">Обложка</a>"));
    assert!(page.contains("/me/books/42/settings#bp-main"));
    assert!(page.contains("class=\"bp-layout\""));
    assert!(page.contains("action=\"/me/books/42/cover\""));
    assert!(page.contains("method=\"post\""));
    assert!(page.contains("enctype=\"multipart/form-data\""));
    assert!(page.contains("name=\"csrf_token\" value=\"&lt;csrf&gt;\""));
    assert!(page.contains("type=\"file\""));
    assert!(page.contains("name=\"cover\""));
    assert!(page.contains("data-cover-slots-form"));
    assert!(page.contains("data-cover-picker-input"));
    assert!(page.contains("data-cover-picker-image"));
    assert!(page.contains("src=\"/assets/cover-picker.js\""));
    assert_eq!(page.matches("data-cover-picker-input").count(), 1);
    assert_eq!(page.matches("data-cover-picker-image").count(), 1);
    assert!(page.contains(r#"<label class="book-cover-picker__frame" for="cover-file""#));
    assert!(page.contains(r#"aria-labelledby="cover-file-label""#));
    assert!(page.contains("Обложка ожидает обработки."));
    assert!(page.contains("Новая обложка станет видна читателям после обработки и модерации."));
    assert!(page.contains("&lt;script&gt;cover&lt;/script&gt;"));
    assert!(!page.contains("<script>cover</script>"));
    assert!(!page.contains("/covers/42/main.webp"));
}
