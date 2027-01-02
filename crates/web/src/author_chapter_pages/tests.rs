//! Author book and chapter UI regression cases, including long-book navigation.
#[test]
fn s020_age_settings_link_is_hidden_until_owner_editor_is_enabled() {
    let book = OwnedBook {
        id: 42,
        title: "Проверка возраста".to_owned(),
    };
    let page = |age_editor_enabled| {
        detail_with_covers_with_demand_page(
            &book,
            false,
            &[],
            "csrf",
            OwnerChapterPageOptions {
                uploads_enabled: false,
                current_public_cover: false,
                demand_count: 0,
                paid_editor_enabled: false,
                age_editor_enabled,
                next: None,
                has_previous_page: false,
            },
        )
        .0
    };
    let disabled = page(false);
    assert!(!disabled.contains("/settings/access-level"));
    let enabled = page(true);
    assert!(enabled.contains("href=\"/me/books/42/settings/access-level\""));
    assert!(enabled.contains("Возрастной уровень книги"));
}

use super::*;

mod covers;

#[test]
fn book_workspace_keeps_release_and_paid_edit_gates_and_parent_navigation() {
    let book = OwnedBook {
        id: 42,
        title: "<bad>".into(),
    };
    let chapters = [
        OwnedChapterSummary {
            id: 11,
            number: 1,
            title: "<free>".into(),
            access: ChapterAccess::Free,
            published: false,
        },
        OwnedChapterSummary {
            id: 12,
            number: 2,
            title: "Paid V1".into(),
            access: ChapterAccess::Paid,
            published: true,
        },
        OwnedChapterSummary {
            id: 13,
            number: 3,
            title: "Paid draft".into(),
            access: ChapterAccess::Paid,
            published: false,
        },
    ];
    let page = |paid_editor_enabled| {
        detail_with_covers_with_demand_page(
            &book,
            true,
            &chapters,
            "<csrf>",
            OwnerChapterPageOptions {
                uploads_enabled: false,
                current_public_cover: false,
                demand_count: 0,
                paid_editor_enabled,
                age_editor_enabled: false,
                next: None,
                has_previous_page: false,
            },
        )
        .0
    };
    let disabled = page(false);
    assert!(disabled.contains("href=\"/me/books\" aria-current=\"location\""));
    assert!(!disabled.contains("aria-current=\"page\""));
    assert!(disabled.contains("/chapters/11/edit"));
    assert!(disabled.contains("/chapters/11/release"));
    assert!(!disabled.contains("/chapters/12/edit"));
    assert!(!disabled.contains("/chapters/13/edit"));
    assert!(!disabled.contains("/chapters/13/release"));
    assert!(disabled.contains("&lt;free&gt;"));
    assert!(disabled.contains("Публикация включена"));
    assert!(disabled.contains("проверки регистрации"));
    let enabled = page(true);
    assert!(enabled.contains("/chapters/12/edit"));
    assert!(!enabled.contains("/chapters/13/edit"));
}

#[test]
fn b12_owner_pages_keep_navigation_for_long_books() {
    let book = OwnedBook {
        id: 42,
        title: "Повесть".to_owned(),
    };
    let chapter = OwnedChapterSummary {
        id: 501,
        number: 501,
        title: "<безопасная>".to_owned(),
        access: ChapterAccess::Free,
        published: true,
    };
    let page = detail_with_covers_with_demand_page(
        &book,
        true,
        &[chapter],
        "csrf",
        OwnerChapterPageOptions {
            uploads_enabled: false,
            current_public_cover: false,
            demand_count: 0,
            paid_editor_enabled: false,
            age_editor_enabled: false,
            next: Some(OwnedChapterCursor {
                number: 501,
                id: 501,
            }),
            has_previous_page: true,
        },
    )
    .0;
    assert!(page.contains("/me/books/42?after=501:501"));
    assert!(page.contains("К первым главам"));
    assert!(page.contains("&lt;безопасная&gt;"));
    assert!(!page.contains("Показаны первые 200 глав"));
}
#[test]
fn paid_controls_explain_unavailability_and_require_enabled_author() {
    let disabled = new_chapter(42, "csrf", "command", false, false, 1).0;
    assert!(disabled.contains("name=\"is_delayed_publication\""));
    assert!(disabled.contains("Сохранение платных глав для этой книги сейчас недоступно."));
    assert!(!disabled.contains("Платные главы доступны после одобрения регистрации книги."));
    assert!(disabled.contains("id=\"chapter-paid\" type=\"checkbox\" disabled"));
    assert!(disabled.contains("name=\"access\" value=\"free\""));
    assert!(disabled.contains("value=\"1\" readonly required"));
    let enabled = new_chapter(42, "csrf", "command", true, true, 7).0;
    assert!(enabled.contains("name=\"is_delayed_publication\""));
    assert!(enabled.contains("Если расписание выключено"));
    assert!(!enabled.contains("назначьте UTC-время"));
    assert!(!enabled.contains("name=\"save_as_draft\""));
    assert!(enabled.contains("value=\"7\" readonly required"));
    assert!(enabled.contains("name=\"auto_number\" value=\"1\""));
    let free_public = new_chapter(42, "csrf", "command", false, true, 3).0;
    assert!(free_public.contains("name=\"is_delayed_publication\""));
    assert!(free_public.contains("value=\"3\" readonly required"));
    assert!(free_public.contains("Платная публикация временно недоступна."));
    assert!(free_public.contains("id=\"chapter-paid\" type=\"checkbox\" disabled"));
    assert!(!free_public.contains("name=\"paid_price_pc\""));
    assert!(enabled.contains("type=\"checkbox\" name=\"access\" value=\"paid\""));
    assert!(enabled.contains("name=\"paid_price_pc\""));
    let priced = new_chapter_with_price(42, "csrf", "command", true, true, 7, 125).0;
    assert!(priced.contains("data-chapter-price value=\"1,25\""));
    assert!(!priced.contains("name=\"default_price_amount\""));
    assert!(enabled.contains("сразу после сохранения"));
    assert!(!enabled.contains("<!--CHAPTER_ACCESS-->"));
    assert!(enabled.contains("/me/books/42/chapters/illustrated"));
    assert!(!disabled.contains("/me/books/42/chapters/illustrated"));
    let pending = new_chapter(42, "csrf", "command", true, false, 1).0;
    assert!(pending.contains("type=\"checkbox\" name=\"access\" value=\"paid\""));
    assert!(pending.contains("name=\"is_delayed_publication\""));
    assert!(!pending.contains("/me/books/42/chapters/illustrated"));
    assert!(!pending.contains("chapter-paid-unavailable"));
    assert!(pending.contains("Обычная глава станет доступна после одобрения регистрации книги."));
    let pending_priced = new_chapter_with_price(42, "csrf", "command", true, false, 1, 175).0;
    assert!(pending_priced.contains(r#"data-chapter-price value="1,75""#));
    let illustrated = illustrated_chapter(42, "csrf", "command").0;
    assert!(illustrated.contains("ui-page-header--stackable"));
    assert!(illustrated.contains("до 49 500 символов"));
    assert!(illustrated.contains(r#"maxlength="49500""#));
    assert!(illustrated.contains(r#"href="/me/books/42/chapters/new""#));
    assert!(illustrated.contains("class=\"container account-layout\""));
    assert!(illustrated.contains("href=\"/me/books\" aria-current=\"page\""));
    assert!(illustrated.contains("enctype=\"multipart/form-data\""));
    assert!(illustrated.contains("name=\"illustration\""));
    assert!(illustrated.contains(r#"class="ui-file-input" id="illustrated-file" type="file""#));
    assert!(illustrated
        .contains(r#"for="illustrated-file" class="ui-button ui-button--ghost ui-file-trigger""#));
    assert!(!illustrated.contains("<!--FILE_INPUT_ID-->"));
    assert!(illustrated.contains("name=\"csrf_token\" value=\"csrf\""));
    let trusted = r#"<script src="/assets/appearance.js"></script>"#;
    assert_eq!(illustrated.matches(trusted).count(), 1);
    assert!(!illustrated.replacen(trusted, "", 1).contains("<script"));
}

#[test]
fn author_title_is_always_escaped() {
    let page = detail(
        &OwnedBook {
            id: 42,
            title: "<img src=x onerror=1>".to_owned(),
        },
        false,
        &[],
        "test-token",
    );
    assert!(page.0.contains("&lt;img"));
    assert!(!page.0.contains("<img src=x"));
}
#[test]
fn release_form_escapes_chapter_body_and_pins_version() {
    let chapter = PendingChapter {
        number: 4,
        title: "<svg onload=1>".into(),
        body: "</pre><script>bad()</script>".into(),
        revision: 3,
        version_id: 86,
    };
    let page = release_chapter(2, 5, &chapter, "token", None);
    assert!(page.0.contains("name=\"version_id\" value=\"86\""));
    assert!(page.0.contains("name=\"expected_revision\" value=\"3\""));
    assert!(page.0.contains("&lt;/pre&gt;"));
    assert!(!page.0.contains("<script>bad()"));
    assert!(page.0.contains("&lt;svg onload=1&gt;"));
    assert!(page.0.contains("account-sidebar"));
    assert!(page
        .0
        .contains("href=\"/me/books\" aria-current=\"location\""));
    assert!(page
        .0
        .contains("tabindex=\"0\" aria-label=\"Текст выбранной редакции\""));
    assert_eq!(
        page.0
            .matches("name=\"expected_revision\" value=\"3\"")
            .count(),
        1
    );
    assert_eq!(
        page.0.matches("name=\"version_id\" value=\"86\"").count(),
        1
    );
    assert_eq!(
        page.0
            .matches("name=\"csrf_token\" value=\"token\"")
            .count(),
        1
    );
    assert!(!page.0.contains("action=\"/logout\""));
    assert!(!page.0.contains("cancel-schedule"));
    assert!(!page.0.contains("name=\"scheduled_utc\""));
    assert!(page.0.contains("/settings#bp-release"));
    assert!(!page.0.contains("смогут читать все"));
    for (status, label, cancellable) in [
        ("pending", "Ожидает выпуска", true),
        ("claimed", "Выпуск выполняется", false),
        ("published", "Опубликовано", false),
        ("cancelled", "Отменено", false),
        ("stale", "Нужно проверить редакцию", true),
        ("<script>bad()</script>", "Состояние недоступно", false),
    ] {
        let page = release_chapter(
            2,
            5,
            &chapter,
            "token",
            Some(&ScheduledChapter {
                scheduled_utc: "2030-11-15T12:00<unsafe>".into(),
                status: status.into(),
            }),
        )
        .0;
        assert!(page.contains(label));
        assert!(page.contains("2030-11-15T12:00&lt;unsafe&gt; UTC"));
        assert!(!page.contains("<unsafe>"));
        assert!(!page.contains("<script>bad()"));
        assert_eq!(page.contains("/cancel-schedule"), cancellable);
        assert_eq!(
            page.matches("name=\"csrf_token\" value=\"token\"").count(),
            if cancellable { 2 } else { 1 }
        );
    }
}

#[test]
fn published_free_chapter_has_edit_link_and_immediate_release_copy() {
    let published_book = OwnedBook {
        id: 42,
        title: "Книга".to_owned(),
    };
    let summary = OwnedChapterSummary {
        id: 55,
        number: 1,
        title: "Редакция".to_owned(),
        access: ChapterAccess::Free,
        published: true,
    };
    let detail_page = detail_with_covers(&published_book, true, &[summary], "csrf", false, false).0;
    assert!(detail_page.contains("/me/books/42/chapters/55/edit"));
    let chapter = OwnedChapter {
        number: 1,
        title: "Новая глава".to_owned(),
        body: "Содержание".to_owned(),
        access: ChapterAccess::Free,
        price_amount: 0,
        revision: 3,
    };
    let page = edit_published_chapter(42, 55, &chapter, "csrf", "command").0;
    assert!(page.contains("Сохранение сразу обновит опубликованную редакцию"));
    assert!(page.contains("href=\"/reader/55\""));
    assert!(page.contains(">Новая глава</a>"));
    assert!(!page.contains("<!--TITLE_HEADING-->"));
    assert!(page.contains("name=\"expected_revision\" value=\"3\""));
    assert!(!page.contains("<!--EDIT_DESCRIPTION-->"));
}

#[test]
fn edit_form_escapes_title_and_textarea_breakout() {
    let chapter = OwnedChapter {
        number: 1,
        title: "<script>alert(1)</script>".to_owned(),
        body: "</textarea><script>evil()</script>".to_owned(),
        access: ChapterAccess::Free,
        price_amount: 0,
        revision: 7,
    };
    let page = edit_chapter(1, 3, &chapter, "token", "key");
    assert!(page.0.contains("value=\"7\""));
    assert!(page.0.contains("&lt;/textarea&gt;"));
    assert!(!page.0.contains("<script>evil()"));
    assert!(!page.0.contains("href=\"/reader/3\""));
    assert!(page.0.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(!page.0.contains("<!--TITLE_HEADING-->"));
    assert_eq!(page.0.matches("<!--AUTHOR_EDITOR_NAV-->").count(), 1);
    assert_eq!(
        page.0
            .matches("class=\"author-editor__field author-editor__inset\"")
            .count(),
        2
    );
    assert!(page.0.contains("class=\"author-editor__body-frame\""));
    assert!(page.0.contains("data-chapter-char-count"));
    assert!(page
        .0
        .contains("href=\"/me/books\" aria-current=\"location\""));
    assert_eq!(
        page.0
            .matches("name=\"csrf_token\" value=\"token\"")
            .count(),
        1
    );
    assert!(!page.0.contains("action=\"/logout\""));
    let paid = edit_published_paid_chapter(
        1,
        3,
        &OwnedChapter {
            access: ChapterAccess::Paid,
            price_amount: 250,
            ..chapter
        },
        "token",
        "key",
    )
    .0;
    assert!(paid
        .split("name=\"title\"")
        .nth(1)
        .unwrap()
        .split('>')
        .next()
        .unwrap()
        .contains("readonly"));
    assert!(paid.contains("Цена неизменна: 2,50 PC."));
    assert!(paid.contains("name=\"expected_revision\" value=\"7\""));
    assert!(!paid.contains("<script>evil()"));
}

#[test]
fn author_book_draft_guidance_does_not_invent_metadata_readiness() {
    let book = OwnedBook {
        id: 42,
        title: "<safe title>".to_owned(),
    };
    let html = detail_with_covers_with_demand_page(
        &book,
        false,
        &[],
        "csrf",
        OwnerChapterPageOptions {
            uploads_enabled: false,
            current_public_cover: false,
            demand_count: 0,
            paid_editor_enabled: false,
            age_editor_enabled: false,
            next: None,
            has_previous_page: false,
        },
    )
    .0;
    assert!(!html.contains("Подготовка к публикации"));
    assert!(!html.contains("Добавьте хотя бы одну бесплатную главу"));
    assert!(!html.contains("Проверьте перед публикацией"));
    assert_eq!(html.matches(">Редактировать описание</a>").count(), 1);
    assert!(!html.contains(">Проверить описание</a>"));
    assert!(!html.contains("Опубликовать книгу"));
    let import = "href=\"/me/books/42/chapters/import\"";
    assert_eq!(html.matches(import).count(), 1);
    assert!(html.find(import).unwrap() < html.find("id=\"author-book-chapters\"").unwrap());
    assert!(!html.contains("action=\"/me/books/42/publish\""));
    assert!(!html.contains("src=\"/covers/42/main.webp\""));
    assert!(html.contains("author-book-workspace__cover-placeholder"));
    assert!(html.contains("href=\"/me/books\" aria-current=\"location\""));
    assert!(html.contains("&lt;safe title&gt;"));
    assert!(!html.contains("<safe title>"));
}

#[test]
fn retired_workspace_has_no_book_publish_form_and_keeps_private_cover() {
    let book = OwnedBook {
        id: 42,
        title: "Роман".to_owned(),
    };
    let chapter = OwnedChapterSummary {
        id: 7,
        number: 1,
        title: "Первая".to_owned(),
        access: ChapterAccess::Free,
        published: false,
    };
    let html = detail_with_covers_with_demand_page(
        &book,
        false,
        &[chapter],
        "<csrf>",
        OwnerChapterPageOptions {
            uploads_enabled: true,
            current_public_cover: true,
            demand_count: 0,
            paid_editor_enabled: false,
            age_editor_enabled: false,
            next: None,
            has_previous_page: false,
        },
    )
    .0;
    assert!(!html.contains("action=\"/me/books/42/publish\""));
    assert!(!html.contains("name=\"csrf_token\""));
    assert!(html.contains("src=\"/me/books/42/cover/main.webp\""));
    assert!(!html.contains("src=\"/covers/42/main.webp\""));
    assert!(!html.contains("Бесплатная глава есть на этой странице"));
    assert!(html.contains("Описание и оформление"));
    assert!(html.contains("Публикация и доступ"));
    assert!(html.contains("Статистика и обратная связь"));
    assert!(html.contains("id=\"author-book-chapters\""));
    assert!(html.contains("id=\"author-book-settings\""));
}

#[test]
fn author_book_published_state_does_not_show_draft_checklist() {
    let book = OwnedBook {
        id: 42,
        title: "Книга".to_owned(),
    };
    let html = detail_with_covers_with_demand_page(
        &book,
        true,
        &[],
        "csrf",
        OwnerChapterPageOptions {
            uploads_enabled: false,
            current_public_cover: false,
            demand_count: 5,
            paid_editor_enabled: false,
            age_editor_enabled: false,
            next: None,
            has_previous_page: false,
        },
    )
    .0;
    assert!(html.contains("Публикация включена"));
    assert!(!html.contains("Подготовка к публикации"));
    assert!(html.contains("href=\"/me/books/42/chapters/import\""));
    assert!(html.contains("Читатели ждут продолжения"));
    assert!(html.contains("href=\"/books/42\""));
}

#[test]
fn chapter_import_preserves_owner_shell_preview_and_explicit_confirmation() {
    let page = import_chapters(42, "<csrf>", "<command>").0;
    assert!(page.contains("class=\"account-sidebar\""));
    assert!(page.contains("href=\"/me/books\" aria-current=\"location\""));
    assert!(!page.contains("aria-current=\"page\""));
    assert!(!page.contains("<!--ACCOUNT_NAVIGATION-->"));
    assert!(page.contains("id=\"chapter-import\""));
    assert!(page.contains("data-book-id=\"42\""));
    assert!(page.contains("id=\"chapter-import-csrf\" type=\"hidden\" value=\"&lt;csrf&gt;\""));
    assert!(
        page.contains("id=\"chapter-import-command\" type=\"hidden\" value=\"&lt;command&gt;\"")
    );
    for id in [
        "chapter-import-file",
        "chapter-import-encoding",
        "chapter-import-text",
        "chapter-import-preview",
        "chapter-import-status",
        "chapter-import-results",
        "chapter-import-confirm",
        "chapter-import-cancel",
        "chapter-import-restart",
    ] {
        assert!(
            page.contains(&format!("id=\"{id}\"")),
            "missing importer ID: {id}"
        );
    }
    assert_eq!(page.matches("id=\"chapter-import-file\"").count(), 1);
    assert_eq!(page.matches("id=\"chapter-import-confirm\"").count(), 1);
    assert!(page.contains("id=\"chapter-import-preview\" class=\"ui-button ui-button--primary\" type=\"button\" disabled"));
    assert!(
        page.contains("id=\"chapter-import-confirm\" class=\"ui-button\" type=\"button\" disabled")
    );
    assert!(page.contains(
        "id=\"chapter-import-cancel\" class=\"ui-button ui-button--ghost\" type=\"button\" hidden"
    ));
    assert!(page.contains("id=\"chapter-import-restart\" class=\"ui-button\" href=\"/me/books/42/chapters/import\" hidden"));
    assert!(page.contains("role=\"status\" aria-live=\"polite\""));
    assert!(page.contains("src=\"/assets/chapter-import.js\""));
    let file_step = page.find("id=\"author-import-file-heading\"").unwrap();
    let preview_step = page.find("id=\"author-import-preview-heading\"").unwrap();
    let confirm_step = page.find("id=\"author-import-confirm-heading\"").unwrap();
    assert!(file_step < preview_step && preview_step < confirm_step);
    assert!(page.contains("Исправить текст и ошибочные границы глав перед импортом"));
    assert!(page.contains("Новые главы добавятся в конец черновика после подтверждения."));
    assert!(page.contains("Существующие главы сохранятся."));
    assert!(page.contains("Обычные главы станут доступны после одобрения регистрации книги."));
    assert!(!page.contains("action=\"/me/books/42/publish\""));
    let public = import_chapters_for_book(42, "<csrf>", "<command>", true).0;
    assert!(public.contains("id=\"chapter-import-delayed\" type=\"checkbox\""));
    assert!(public.contains("Без галочки главы доступны сразу после импорта."));
    assert!(!page.contains("id=\"chapter-import-delayed\""));
}
