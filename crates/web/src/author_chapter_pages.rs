//! Actual author book/chapter pages: no placeholder books or fabricated chapters.
use axum::response::Html;
use tor_books::schemas::ScheduledChapter;
#[cfg(test)]
use tor_books::services::authoring::{ChapterAccess, OwnedChapterCursor, OwnedChapterSummary};
use tor_books::services::authoring::{OwnedBook, OwnedChapter, PendingChapter};

use crate::pages::{escape_html, private_account_layout as layout};

mod book_properties;
#[cfg(test)]
mod book_workspace;
pub(crate) use book_properties::cover_form;
#[cfg(test)]
pub use book_workspace::detail_with_covers_with_demand_page;

/// The form exists only when a signed source store and cover worker are enabled.
#[cfg(test)]
pub fn detail_with_covers(
    book: &OwnedBook,
    published: bool,
    chapters: &[OwnedChapterSummary],
    csrf: &str,
    uploads_enabled: bool,
    current_public_cover: bool,
) -> Html<String> {
    detail_with_covers_with_demand(
        book,
        published,
        chapters,
        csrf,
        uploads_enabled,
        current_public_cover,
        0,
    )
}

#[cfg(test)]
pub fn detail_with_covers_with_demand(
    book: &OwnedBook,
    published: bool,
    chapters: &[OwnedChapterSummary],
    csrf: &str,
    uploads_enabled: bool,
    current_public_cover: bool,
    demand_count: i64,
) -> Html<String> {
    detail_with_covers_with_demand_page(
        book,
        published,
        chapters,
        csrf,
        OwnerChapterPageOptions {
            uploads_enabled,
            current_public_cover,
            demand_count,
            paid_editor_enabled: false,
            age_editor_enabled: false,
            next: None,
            has_previous_page: false,
        },
    )
}

#[cfg(test)]
pub struct OwnerChapterPageOptions {
    pub uploads_enabled: bool,
    pub current_public_cover: bool,
    pub demand_count: i64,
    pub paid_editor_enabled: bool,
    pub age_editor_enabled: bool,
    pub next: Option<OwnedChapterCursor>,
    pub has_previous_page: bool,
}
/// H-09: private owner-only import preview (legacy draft view).
pub fn import_chapters(book_id: i64, csrf: &str, command_key: &str) -> Html<String> {
    import_chapters_for_book(book_id, csrf, command_key, false)
}

pub fn import_chapters_for_book(
    book_id: i64,
    csrf: &str,
    command_key: &str,
    published: bool,
) -> Html<String> {
    render_import_chapters(book_id, csrf, command_key, published, false)
}

/// Temporary explicit preview-only entry point while structured confirmation
/// is developed in the same draft PR. Never enable the legacy text writer
/// from this screen or present a successful save before that writer exists.
pub(crate) fn import_chapters_local_preview(
    book_id: i64,
    csrf: &str,
    command_key: &str,
    published: bool,
) -> Html<String> {
    render_import_chapters(book_id, csrf, command_key, published, true)
}

fn render_import_chapters(
    book_id: i64,
    csrf: &str,
    command_key: &str,
    published: bool,
    local_preview: bool,
) -> Html<String> {
    let nav_path = format!("/me/books/{book_id}/chapters/import");
    let navigation = crate::pages::account_navigation(&nav_path, csrf);
    let hint = if published {
        "Новые главы будут добавлены в конец книги. Номера должны быть больше всех сохранённых номеров."
    } else {
        "Новые главы станут доступны после одобрения регистрации книги."
    };
    let publication_option = if published {
        r#"<label class="author-import-page__field"><span><input id="chapter-import-delayed" type="checkbox"> Отложенная публикация</span><span>Без галочки главы доступны сразу после импорта. С галочкой главы ждут ручного выпуска или расписания книги.</span></label>"#
    } else {
        ""
    };
    let confirmation_hint = if local_preview {
        "Предпросмотр работает локально. Запись через новый импортёр ещё не подключена."
    } else if published {
        "Проверьте выбранный режим публикации перед подтверждением."
    } else {
        "Обычные главы станут доступны после одобрения регистрации книги."
    };
    let html = include_str!("../templates/author_import_chapters.html")
        .replace("<!--ACCOUNT_NAVIGATION-->", &navigation)
        .replace("<!--BOOK_ID-->", &book_id.to_string())
        .replace("<!--CSRF_TOKEN-->", &escape_html(csrf))
        .replace("<!--COMMAND_KEY-->", &escape_html(command_key))
        .replace(
            "<!--FILE_PICKER_TRIGGER-->",
            &include_str!("../templates/file_picker_trigger.html")
                .replace("<!--FILE_INPUT_ID-->", "chapter-import-file"),
        )
        .replace("<!--IMPORT_MODE_HINT-->", hint)
        .replace("<!--PUBLICATION_OPTION-->", publication_option)
        .replace("<!--CONFIRMATION_HINT-->", confirmation_hint)
        .replace(
            "<!--LOCAL_PREVIEW_ATTR-->",
            if local_preview { " data-local-preview=\"true\"" } else { "" },
        )
        .replace(
            "<!--LEGACY_EDITOR_ATTR-->",
            if local_preview { " hidden" } else { "" },
        )
        .replace(
            "<!--IMPORT_FILE_ACCEPT-->",
            if local_preview {
                ".txt,text/plain"
            } else {
                ".txt,.md,.docx,.zip,text/plain,text/markdown,application/zip,application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            },
        )
        .replace(
            "<!--IMPORT_FORMAT_HINT-->",
            if local_preview {
                "TXT до 30 МБ. UTF-8 или Windows-1251. Количество глав не ограничено отдельно. Одна глава — до 50 000 символов."
            } else {
                "Исходный файл до 1,25 МБ. В ZIP до 100 файлов TXT, MD или DOCX. После извлечения до 700 КБ UTF-8 и 500 глав."
            },
        )
        .replace(
            "<!--LOCAL_PREVIEW_RESULTS-->",
            if local_preview {
                include_str!("../templates/chapter_import_local_preview.html")
            } else {
                ""
            },
        )
        .replace(
            "<!--IMPORT_SCRIPT_QUERY-->",
            if local_preview { "?part=local-v1" } else { "" },
        );
    layout(
        "Импорт глав из файла",
        "Проверка файла и явное подтверждение режима публикации.",
        &html,
    )
}

pub fn new_chapter(
    book_id: i64,
    csrf: &str,
    command_key: &str,
    paid_enabled: bool,
    is_public: bool,
    next_number: i32,
) -> Html<String> {
    // The checkbox remains visible when protected publication is unavailable.
    // Only an enabled publisher may expose a successful paid submission.
    let access_fields = if paid_enabled {
        r#"<div class="author-editor__paid-controls is-wide">
          <label class="author-editor__check"><input id="chapter-paid" type="checkbox" name="access" value="paid" data-chapter-paid-toggle><strong>Платная глава</strong></label>
          <div class="author-editor__field author-editor__price-active">
            <label for="chapter-price">Цена (PC)</label>
            <input class="ui-input" id="chapter-price" name="paid_price_pc" type="text" inputmode="decimal" maxlength="20" data-chapter-price value="0">
          </div>
          <div class="author-editor__field author-editor__price-inactive">
            <label for="chapter-price-inactive">Цена (PC)</label>
            <input class="ui-input" id="chapter-price-inactive" type="text" placeholder="—" disabled>
          </div>
        </div>"#.to_owned()
    } else {
        let reason = if is_public {
            "Платная публикация временно недоступна."
        } else {
            "Платные главы доступны после одобрения регистрации книги."
        };
        format!(
            r#"<div class="author-editor__paid-controls is-wide">
              <label class="author-editor__check"><input id="chapter-paid" type="checkbox" disabled aria-describedby="chapter-paid-unavailable"><strong>Платная глава</strong></label>
              <div class="author-editor__field">
                <label for="chapter-price-inactive">Цена (PC)</label>
                <input class="ui-input" id="chapter-price-inactive" type="text" placeholder="—" disabled>
              </div>
              <p class="author-editor__hint" id="chapter-paid-unavailable">{reason}</p>
            </div>
            <input type="hidden" name="access" value="free">
            <input type="hidden" name="price_amount" value="0">"#
        )
    };
    let illustrated_link = if paid_enabled && is_public {
        format!(
            "<p><a href=\"/me/books/{book_id}/chapters/illustrated\">Добавить платную главу с иллюстрацией</a></p>"
        )
    } else {
        String::new()
    };
    let html = include_str!("../templates/author_new_chapter.html")
        .replace(
            "<!--ACCOUNT_NAVIGATION-->",
            &crate::pages::account_navigation(&format!("/me/books/{book_id}"), csrf),
        )
        .replace("<!--BOOK_ID-->", &book_id.to_string())
        .replace("<!--CSRF_TOKEN-->", &escape_html(csrf))
        .replace("<!--COMMAND_KEY-->", &escape_html(command_key))
        .replace("<!--NEXT_NUMBER-->", &next_number.to_string())
        .replace("<!--CHAPTER_ACCESS-->", &access_fields)
        .replace(
            "<!--SCHEDULE_OPTION-->",
            r#"<div class="author-editor__field is-wide"><label class="author-editor__check"><input type="checkbox" name="is_delayed_publication" value="1">
                   <strong>Отложенная публикация</strong></label>
                   <details class="author-workspace__more"><summary>Условия отложенной публикации</summary>
                   <p class="account-profile__hint">Бесплатные и платные главы попадают в общую очередь.
                   До одобрения регистрации выпуск недоступен.
                   Если расписание выключено, глава останется в отложке до ручного выпуска или включения расписания.</p></details></div>"#,
        )
        .replace("<!--CHAPTER_HEADING-->", "Новая глава")
        .replace(
            "<!--CHAPTER_INFO-->",
            if is_public {
                "Без отложенного выпуска глава публикуется сразу после сохранения."
            } else {
                "Обычная глава станет доступна после одобрения регистрации книги."
            },
        )
        .replace("<!--SAVE_LABEL-->", "Сохранить главу")
        .replace("<!--PAID_IMAGE_LINK-->", &illustrated_link);
    layout("Добавить главу", "Публикация главы автором", &html)
}

/// Prefill the displayed PC price; only the paid checkbox selects paid access.
pub fn new_chapter_with_price(
    book_id: i64,
    csrf: &str,
    command_key: &str,
    paid_enabled: bool,
    is_public: bool,
    next_number: i32,
    price_minor: i64,
) -> Html<String> {
    let html = new_chapter(
        book_id,
        csrf,
        command_key,
        paid_enabled,
        is_public,
        next_number,
    );
    if paid_enabled && price_minor > 0 {
        let price_pc = crate::pc_amount::amount(price_minor);
        Html(html.0.replace(
            r#"data-chapter-price value="0""#,
            &format!(r#"data-chapter-price value="{price_pc}""#),
        ))
    } else {
        html
    }
}

/// Initial end-to-end paid author scenario: one image at the end of the
/// chapter. Browser never sees S3 keys; server freezes its asset ID with B text.
pub fn illustrated_chapter(book_id: i64, csrf: &str, command_key: &str) -> Html<String> {
    let content = format!(
        r#"<header class="ui-page-header ui-page-header--stackable">
          <div class="ui-page-header__content"><h1 class="ui-page-header__title">Платная глава с иллюстрацией</h1>
          <p class="ui-page-header__text">Книга №{book_id} · Изображение появится в конце главы. После публикации заменить его можно только в новой редакции.</p></div>
          <a class="ui-button ui-button--ghost" href="/me/books/{book_id}/chapters/new">Вернуться к обычной форме</a></header>
          <form class="author-editor__panel author-editor__fields" action="/me/books/{book_id}/chapters/illustrated" method="post" enctype="multipart/form-data" autocomplete="off">
            <input type="hidden" name="csrf_token" value="{}">
            <input type="hidden" name="command_key" value="{}">
            <div class="author-editor__field"><label for="illustrated-number">Номер главы</label>
            <input class="ui-input" id="illustrated-number" name="number" type="number" min="1" max="1000000" value="1" required>
            </div><div class="author-editor__field"><label for="illustrated-title">Название</label>
            <input class="ui-input" id="illustrated-title" name="title" type="text" maxlength="200" required>
            </div><div class="author-editor__field"><label for="illustrated-price">Цена (PC)</label>
            <input class="ui-input" id="illustrated-price" name="price_pc" type="text" inputmode="decimal" pattern="[0-9]+([.,][0-9]{{1,2}})?" maxlength="20" value="1" required>
            </div><div class="author-editor__field is-wide"><label for="illustrated-body">Текст главы (Markdown, до 49 500 символов)</label>
            <textarea class="ui-textarea author-editor__body" id="illustrated-body" name="body" rows="14" maxlength="49500" required></textarea>
            </div><div class="author-editor__field is-wide ui-file-picker">
            <span>Иллюстрация PNG, JPEG или WebP (до 8 МиБ)</span>
            <input class="ui-file-input" id="illustrated-file" type="file" name="illustration"
                   accept="image/png,image/jpeg,image/webp,.png,.jpg,.jpeg,.webp" required>
            {file_trigger}
            <p class="account-profile__hint">Изображение проверяется и шифруется отдельно. При потере ответа повторите отправку без изменения файла и текста.</p>
            </div><div class="author-editor__field is-wide"><div class="ui-form-actions">
            <button class="ui-button ui-button--primary" type="submit">Сохранить платную главу с иллюстрацией</button>
            </div></div>
          </form>"#,
        escape_html(csrf),
        escape_html(command_key),
        file_trigger = include_str!("../templates/file_picker_trigger.html")
            .replace("<!--FILE_INPUT_ID-->", "illustrated-file"),
    );
    layout(
        "Платная глава с иллюстрацией",
        "Создание зашифрованной редакции с изображением по образцу NEwBOO.",
        &crate::pages::account_workspace(
            "/me/books",
            csrf,
            "author-workspace author-editor",
            &content,
        ),
    )
}

pub fn edit_chapter(
    book_id: i64,
    chapter_id: i64,
    chapter: &OwnedChapter,
    csrf: &str,
    command_key: &str,
) -> Html<String> {
    edit_chapter_mode(
        book_id,
        chapter_id,
        chapter,
        csrf,
        command_key,
        false,
        false,
    )
}

/// A published free chapter uses the same NEwBOO-style editor and save action,
/// but its new version is made readable atomically on the first POST.
pub fn edit_published_chapter(
    book_id: i64,
    chapter_id: i64,
    chapter: &OwnedChapter,
    csrf: &str,
    command_key: &str,
) -> Html<String> {
    edit_chapter_mode(book_id, chapter_id, chapter, csrf, command_key, true, false)
}

/// Verified paid editor: metadata is frozen; Save publishes encrypted V2.
pub fn edit_published_paid_chapter(
    book_id: i64,
    chapter_id: i64,
    chapter: &OwnedChapter,
    csrf: &str,
    command_key: &str,
) -> Html<String> {
    edit_chapter_mode(book_id, chapter_id, chapter, csrf, command_key, true, true)
}

fn edit_chapter_mode(
    book_id: i64,
    chapter_id: i64,
    chapter: &OwnedChapter,
    csrf: &str,
    command_key: &str,
    published: bool,
    paid: bool,
) -> Html<String> {
    let description = if paid {
        "После сохранения новая платная редакция появится только после проверки закрытого S3. Старая купленная редакция останется доступной. Номер, название и цена не изменяются."
    } else if published {
        "Сохранение сразу обновит опубликованную редакцию. Предыдущая версия останется в истории."
    } else {
        "Редакция остаётся закрытой до выпуска книги или главы."
    };
    // NEwBOO has a "В главу" action. The TOR title itself opens the
    // published reader view; a draft has no publicly readable URL.
    let title_in_heading = if published {
        format!(
            "<a class=\"author-chapter-view-link\" href=\"/reader/{chapter_id}\" title=\"Открыть главу для чтения\">{}</a>",
            escape_html(&chapter.title)
        )
    } else {
        escape_html(&chapter.title)
    };
    let html = include_str!("../templates/author_edit_chapter.html")
        .replace(
            "<!--ACCOUNT_NAVIGATION-->",
            &crate::pages::account_navigation(&format!("/me/books/{book_id}"), csrf),
        )
        .replace(
            "<!--EDIT_EYEBROW-->",
            if published {
                "Опубликовано"
            } else {
                "Черновик"
            },
        )
        .replace("<!--EDIT_DESCRIPTION-->", description)
        .replace("<!--BOOK_ID-->", &book_id.to_string())
        .replace("<!--CHAPTER_ID-->", &chapter_id.to_string())
        .replace("<!--REVISION-->", &chapter.revision.to_string())
        .replace("<!--NUMBER-->", &chapter.number.to_string())
        .replace("<!--TITLE_HEADING-->", &title_in_heading)
        .replace("<!--TITLE-->", &escape_html(&chapter.title))
        .replace("<!--TITLE_READONLY-->", if paid { "readonly" } else { "" })
        .replace(
            "<!--EDIT_PRICE-->",
            if paid {
                format!(
                    "<p>Цена неизменна: {} PC.</p>",
                    crate::pc_amount::amount(chapter.price_amount)
                )
            } else {
                String::new()
            }
            .as_str(),
        )
        .replace("<!--BODY-->", &escape_html(&chapter.body))
        .replace("<!--CSRF_TOKEN-->", &escape_html(csrf))
        .replace("<!--COMMAND_KEY-->", &escape_html(command_key));
    layout("Редактировать главу", "Закрытый редактор черновика.", &html)
}

/// Identical, read-only navigation above and below the chapter editor.
pub(crate) fn with_editor_navigation(
    html: Html<String>,
    book: i64,
    navigation: Option<(String, Option<i64>, Option<i64>, bool)>,
) -> Html<String> {
    let (book_link, nav) = if let Some((title, previous, next, has_next)) = navigation {
        let title = escape_html(&title);
        let book_link =
            format!(r#"<p class="author-editor__book"><a href="/me/books/{book}">{title}</a></p>"#);
        let previous = previous.map_or_else(
            || r#"<span class="author-editor-nav__arrow" aria-disabled="true" aria-label="Нет доступной предыдущей главы">←</span>"#.to_owned(),
            |id| format!(r#"<a class="ui-button ui-button--ghost author-editor-nav__arrow" rel="prev" href="/me/books/{book}/chapters/{id}/edit" aria-label="Предыдущая глава" title="Предыдущая глава">←</a>"#),
        );
        let next = match next {
            Some(id) => format!(r#"<a class="ui-button ui-button--ghost author-editor-nav__arrow" rel="next" href="/me/books/{book}/chapters/{id}/edit" aria-label="Следующая глава" title="Следующая глава">→</a>"#),
            None if !has_next => format!(r#"<a class="ui-button ui-button--ghost author-editor-nav__arrow" rel="next" href="/me/books/{book}/chapters/new" aria-label="Создать следующую главу" title="Создать следующую главу">→</a>"#),
            None => r#"<span class="author-editor-nav__arrow" aria-disabled="true" aria-label="Следующая глава недоступна для редактирования">→</span>"#.to_owned(),
        };
        let nav = format!(
            r#"<nav class="author-editor-nav" aria-label="Навигация редактора по главам">{previous}<a class="ui-button ui-button--ghost" href="/me/books/{book}#author-book-chapters">Оглавление</a>{next}</nav>"#
        );
        (book_link, nav)
    } else {
        // A failed lookup is not evidence that the current chapter is last.
        (String::new(), String::new())
    };
    Html(
        html.0
            .replace("<!--AUTHOR_EDITOR_BOOK-->", &book_link)
            .replace("<!--AUTHOR_EDITOR_NAV-->", &nav),
    )
}

#[cfg(test)]
mod editor_navigation_tests {
    use super::*;

    #[test]
    fn editor_navigation_distinguishes_last_from_unavailable_neighbor() {
        let shell = || {
            Html(
                "<!--AUTHOR_EDITOR_BOOK--><!--AUTHOR_EDITOR_NAV--><!--AUTHOR_EDITOR_NAV-->"
                    .to_owned(),
            )
        };
        let next = with_editor_navigation(
            shell(),
            7,
            Some(("<book>".into(), Some(11), Some(42), true)),
        )
        .0;
        assert_eq!(
            next.matches("href=\"/me/books/7/chapters/42/edit\"")
                .count(),
            2
        );
        assert_eq!(
            next.matches("href=\"/me/books/7/chapters/11/edit\"")
                .count(),
            2
        );
        assert!(next.contains("&lt;book&gt;"));
        assert!(!next.contains("<book>"));
        assert!(!next.contains("/chapters/new"));
        assert_eq!(next.matches("#author-book-chapters").count(), 2);
        let last = with_editor_navigation(shell(), 7, Some(("Book".into(), None, None, false))).0;
        assert_eq!(last.matches("/me/books/7/chapters/new").count(), 2);
        assert!(!last.contains("rel=\"prev\""));
        let unavailable =
            with_editor_navigation(shell(), 7, Some(("Book".into(), None, None, true))).0;
        assert!(!unavailable.contains("/chapters/new"));
        assert!(!unavailable.contains("rel=\"next\""));
        assert_eq!(with_editor_navigation(shell(), 7, None).0, "");
    }
}

/// Confirmation is a separate page; the text and immutable version are shown
/// to the owner immediately before an explicit publication POST.
pub fn release_chapter(
    book_id: i64,
    chapter_id: i64,
    chapter: &PendingChapter,
    csrf: &str,
    schedule: Option<&ScheduledChapter>,
) -> Html<String> {
    let schedule_status = match schedule {
        Some(s) => format!(
            "<p class=\"author-editor__notice author-release__status\" role=\"status\">Расписание: {} UTC · {}</p>",
            escape_html(&s.scheduled_utc),
            match s.status.as_str() {
                "pending" => "Ожидает выпуска",
                "claimed" => "Выпуск выполняется",
                "published" => "Опубликовано",
                "cancelled" => "Отменено",
                "stale" => "Нужно проверить редакцию",
                _ => "Состояние недоступно",
            }
        ),
        None => String::new(),
    };
    let cancel_form = if schedule.is_some_and(|s| s.status == "pending" || s.status == "stale") {
        format!(
            r#"<form class="author-release__cancel" method="post" action="/me/books/{book_id}/chapters/{chapter_id}/cancel-schedule">
               <input type="hidden" name="csrf_token" value="{}">
               <div class="author-editor__actions"><button class="ui-button ui-button--ghost" type="submit">Отменить отложенный выпуск</button></div>
               </form>"#,
            escape_html(csrf)
        )
    } else {
        String::new()
    };
    let content = include_str!("../templates/author_release_chapter.html")
        .replace(
            "<!--ACCOUNT_NAVIGATION-->",
            &crate::pages::account_navigation(&format!("/me/books/{book_id}"), csrf),
        )
        .replace("<!--BOOK_ID-->", &book_id.to_string())
        .replace("<!--CHAPTER_ID-->", &chapter_id.to_string())
        .replace("<!--NUMBER-->", &chapter.number.to_string())
        .replace("<!--REVISION-->", &chapter.revision.to_string())
        .replace("<!--VERSION_ID-->", &chapter.version_id.to_string())
        .replace("<!--SCHEDULE_STATUS-->", &schedule_status)
        .replace("<!--CANCEL_FORM-->", &cancel_form)
        .replace("<!--CSRF_TOKEN-->", &escape_html(csrf))
        .replace("<!--TITLE-->", &escape_html(&chapter.title))
        .replace("<!--BODY-->", &escape_html(&chapter.body));
    layout(
        "Выпустить главу",
        "Подтверждение публикации выбранной версии.",
        &content,
    )
}
#[cfg(test)]
pub fn detail(
    book: &OwnedBook,
    published: bool,
    chapters: &[OwnedChapterSummary],
    csrf: &str,
) -> Html<String> {
    detail_with_covers(book, published, chapters, csrf, false, false)
}
#[cfg(test)]
mod tests;
