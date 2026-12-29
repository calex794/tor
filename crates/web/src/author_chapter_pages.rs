//! Actual author book/chapter pages: no placeholder books or fabricated chapters.
use axum::response::Html;
use tor_books::schemas::ScheduledChapter;
use tor_books::services::authoring::{
    ChapterAccess, OwnedBook, OwnedChapter, OwnedChapterCursor, OwnedChapterSummary, PendingChapter,
};

use crate::pages::{escape_html, private_account_layout as layout};

mod book_workspace;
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

pub struct OwnerChapterPageOptions {
    pub uploads_enabled: bool,
    pub current_public_cover: bool,
    pub demand_count: i64,
    pub paid_editor_enabled: bool,
    pub age_editor_enabled: bool,
    pub next: Option<OwnedChapterCursor>,
    pub has_previous_page: bool,
}
fn cover_status(latest_job: Option<&str>) -> &'static str {
    match latest_job {
        Some("pending") => "Обложка ожидает обработки.",
        Some("running") | Some("ready") => "Обложка обрабатывается.",
        Some("done") | Some("moderation_pending") => "Обложка обработана и ожидает модератора.",
        Some("moderation_approved") => "Обложка одобрена модератором.",
        Some("moderation_rejected") => "Модератор отклонил обложку. Загрузите другой файл.",
        Some("moderation_superseded") => "Ожидание решения по новой обложке.",
        Some("moderation_legacy") => "Обложка опубликована до введения модерации.",
        Some("superseded") => "Обложка заменена более новой версией.",
        Some("dead") => "Ошибка обработки обложки. Загрузите другой файл.",
        _ => "Обложка ещё не загружена.",
    }
}
/// BOOK-PROPERTIES-V1: common navigation for the index and the cover pane.
pub(crate) fn book_properties_navigation(
    id: i64,
    cover_enabled: bool,
    cover_active: bool,
) -> String {
    let prefix = if cover_active {
        format!("/me/books/{id}/settings")
    } else {
        String::new()
    };
    let cover = if cover_enabled {
        format!("/me/books/{id}/settings/covers")
    } else {
        format!("{prefix}#bp-cover")
    };
    let current = if cover_active {
        r#" aria-current="page""#
    } else {
        ""
    };
    format!(
        r##"<nav class="bp-index" aria-label="Свойства книги">
<a href="{prefix}#bp-main">Основное</a><a href="{prefix}#bp-origin">Оригинал и связи</a>
<a href="{cover}"{current}>Обложка</a><a href="{prefix}#bp-access">Доступ и цены</a>
<a href="{prefix}#bp-release">Публикация</a><a href="{prefix}#bp-team">Команда и права</a>
<a href="{prefix}#bp-status">Статус и удаление</a></nav>"##
    )
}

/// BOOK-PROPERTIES-V1 cover pane; one real moderated upload slot.
pub fn cover_settings(
    book: &OwnedBook,
    csrf: &str,
    latest_job: Option<&str>,
    current_public_cover: bool,
) -> Html<String> {
    let title = escape_html(&book.title);
    let image = if current_public_cover {
        format!(
            r#"<img class="book-cover-picker__image" src="/covers/{}/main.webp" alt="Обложка книги «{title}»" loading="lazy" data-cover-picker-image>"#,
            book.id
        )
    } else {
        r#"<img class="book-cover-picker__image" alt="Предварительный просмотр выбранной обложки" data-cover-picker-image hidden>"#
            .to_owned()
    };
    let nav_path = format!("/me/books/{}/settings/covers", book.id);
    let navigation = crate::pages::account_navigation(&nav_path, csrf);
    let html = include_str!("../templates/author_cover_settings.html")
        .replace("<!--ACCOUNT_NAVIGATION-->", &navigation)
        .replace(
            "<!--PROPERTIES_NAVIGATION-->",
            &book_properties_navigation(book.id, true, true),
        )
        .replace("<!--BOOK_TITLE-->", &title)
        .replace("<!--BOOK_ID-->", &book.id.to_string())
        .replace("<!--CSRF_TOKEN-->", &escape_html(csrf))
        .replace("<!--COVER_STATUS-->", cover_status(latest_job))
        .replace("<!--COVER_IMAGE-->", &image)
        .replace(
            "<!--PLACEHOLDER_HIDDEN-->",
            if current_public_cover { "hidden" } else { "" },
        )
        .replace(
            "<!--CURRENT_COVER_STATE-->",
            if current_public_cover {
                "Текущая обложка доступна читателям."
            } else {
                "Нет доступной читателям обложки."
            },
        )
        .replace(
            "<!--FILE_LABEL-->",
            if current_public_cover {
                "Текущая обложка"
            } else {
                "Файл не выбран"
            },
        );
    layout("Свойства книги", "Изменение обложки своей книги.", &html)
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
    let nav_path = format!("/me/books/{book_id}/chapters/import");
    let navigation = crate::pages::account_navigation(&nav_path, csrf);
    let hint = if published {
        "Новые главы будут добавлены в конец книги как черновики. Номера должны быть больше всех сохранённых номеров. Публикация выполняется отдельно."
    } else {
        "Новые главы добавятся в конец черновика после подтверждения."
    };
    let html = include_str!("../templates/author_import_chapters.html")
        .replace("<!--ACCOUNT_NAVIGATION-->", &navigation)
        .replace("<!--BOOK_ID-->", &book_id.to_string())
        .replace("<!--CSRF_TOKEN-->", &escape_html(csrf))
        .replace("<!--COMMAND_KEY-->", &escape_html(command_key))
        .replace("<!--IMPORT_MODE_HINT-->", hint);
    layout(
        "Импорт глав из файла",
        "Проверка файла и явное подтверждение без автоматической публикации.",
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
            "Платные главы доступны после публикации книги."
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
    let illustrated_link = if paid_enabled {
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
            if is_public {
                r#"<div class="author-editor__field is-wide"><label class="author-editor__check"><input type="checkbox" name="is_delayed_publication" value="1">
                   <strong>Отложенная публикация</strong></label>
                   <details class="author-workspace__more"><summary>Условия отложенной публикации</summary>
                   <p class="account-profile__hint">Для бесплатной главы после сохранения назначьте UTC-время.
                   Для платной главы заранее включите расписание книги:
                   шифрованная версия будет открыта только в ближайший слот.</p></details></div>"#
            } else {
                ""
            },
        )
        .replace("<!--CHAPTER_HEADING-->", "Новая глава")
        .replace(
            "<!--CHAPTER_INFO-->",
            if is_public {
                "Без отложенного выпуска глава публикуется сразу после сохранения."
            } else {
                "Глава сохранится в черновике книги."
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
        r#"<div class="auth-card author-chapter-card">
          <p class="eyebrow">Кабинет автора · книга №{book_id}</p>
          <h1>Платная глава с иллюстрацией</h1>
          <p>Одно изображение появится в конце главы. После публикации менять его нельзя: новая редакция создаётся отдельно.</p>
          <form class="auth-form author-form" action="/me/books/{book_id}/chapters/illustrated" method="post" enctype="multipart/form-data" autocomplete="off">
            <input type="hidden" name="csrf_token" value="{}">
            <input type="hidden" name="command_key" value="{}">
            <label for="illustrated-number">Номер главы</label>
            <input id="illustrated-number" name="number" type="number" min="1" max="1000000" value="1" required>
            <label for="illustrated-title">Название</label>
            <input id="illustrated-title" name="title" type="text" maxlength="200" required>
            <label for="illustrated-price">Цена (PC)</label>
            <input id="illustrated-price" name="price_pc" type="text" inputmode="decimal" pattern="[0-9]+([.,][0-9]{{1,2}})?" maxlength="20" value="1" required>
            <label for="illustrated-body">Текст главы (Markdown, до 50 000 символов)</label>
            <textarea id="illustrated-body" name="body" rows="14" maxlength="49500" required></textarea>
            <label for="illustrated-file">Иллюстрация PNG, JPEG или WebP (до 8 МиБ)</label>
            <input id="illustrated-file" type="file" name="illustration"
                   accept="image/png,image/jpeg,image/webp,.png,.jpg,.jpeg,.webp" required>
            <p class="account-profile__hint">Изображение проверяется и шифруется отдельно. При потере ответа повторите отправку без изменения файла и текста.</p>
            <button class="button" type="submit">Сохранить платную главу с иллюстрацией</button>
          </form>
          <p class="auth-card__footer"><a href="/me/books/{book_id}/chapters/new">Вернуться к обычной форме</a></p>
        </div>"#,
        escape_html(csrf),
        escape_html(command_key),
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
