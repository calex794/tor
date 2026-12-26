//! Owner book workspace; rendering only, with the existing publication gates.
use super::{
    cover_status, escape_html, layout, ChapterAccess, OwnedBook, OwnedChapterCursor,
    OwnedChapterSummary, OwnerChapterPageOptions,
};
use axum::response::Html;
use std::fmt::Write;

pub fn detail_with_covers_with_demand_page(
    book: &OwnedBook,
    published: bool,
    chapters: &[OwnedChapterSummary],
    csrf: &str,
    options: OwnerChapterPageOptions<'_>,
) -> Html<String> {
    let OwnerChapterPageOptions {
        uploads_enabled,
        latest_job,
        current_public_cover,
        demand_count,
        paid_editor_enabled,
        age_editor_enabled,
        next,
        has_previous_page,
    } = options;
    let publication = if published {
        format!(
            "<a class=\"ui-button ui-button--ghost\" href=\"/books/{}\">Открыть страницу книги</a>",
            book.id
        )
    } else if chapters.is_empty() {
        let hint = if has_previous_page {
            "Вернитесь к первым главам, чтобы опубликовать книгу."
        } else {
            "Сначала добавьте бесплатную главу, затем опубликуйте книгу."
        };
        format!("<p class=\"author-book-workspace__hint\">{hint}</p>")
    } else {
        format!(
            r#"<form class="author-book-workspace__publish" method="post" action="/me/books/{}/publish">
<input type="hidden" name="csrf_token" value="{}">
<button class="ui-button ui-button--ghost" type="submit">Опубликовать книгу</button></form>"#,
            book.id,
            escape_html(csrf)
        )
    };
    let import = format!("<a class=\"ui-button ui-button--ghost\" href=\"/me/books/{}/chapters/import\">Импорт глав из файла</a>", book.id);
    let age_link = if age_editor_enabled {
        format!(
            "<a href=\"/me/books/{}/settings/access-level\">Возрастной уровень книги (18+/21+)</a>",
            book.id
        )
    } else {
        String::new()
    };
    let mut extras = format!(
        r#"<section class="author-book-workspace__panel" aria-label="Статистика книги">
<h2>Статистика книги</h2><p><a href="/books/{}/stats/reading?days=7">Чтение, возвраты и продажи</a> · <a href="/books/{}/stats">Все показатели и CSV</a></p></section>"#,
        book.id, book.id
    );
    if published {
        write!(extras, "<section class=\"author-book-workspace__panel\" aria-label=\"Ожидание продолжения\"><h2>Читатели ждут продолжения</h2><p>Запросов после последней опубликованной главы: <strong>{demand_count}</strong></p><p class=\"author-book-workspace__hint\">Только подтверждённые читатели текущей границы книги.</p></section>").expect("write String");
    }
    let (state, note) = if published {
        (
            "Публикация включена",
            "Доступ читателей зависит от проверки регистрации и действующих ограничений.",
        )
    } else {
        (
            "В ожидании публикации книги",
            "Книга пока недоступна читателям.",
        )
    };
    let cover_preview = workspace_cover(book, csrf, uploads_enabled, latest_job, current_public_cover);
    // This view only knows the chapters on the current page, not a global
    // content checklist or registration/moderation readiness.
    let preparation_panel = if published {
        String::new()
    } else {
        let chapter_hint = if chapters.iter().any(|c| c.access == ChapterAccess::Free) {
            "Бесплатная глава есть на этой странице"
        } else if has_previous_page {
            "Проверьте бесплатные главы на предыдущих страницах"
        } else {
            "Добавьте хотя бы одну бесплатную главу"
        };
        format!(
            r#"<section class="author-book-workspace__panel author-book-workspace__preparation" aria-labelledby="author-book-preparation">
<div class="author-book-workspace__panel-heading">
<div><p class="author-book-workspace__kicker">Следующий шаг</p>
<h2 id="author-book-preparation">Подготовка к публикации</h2></div>
<span class="author-book-state is-draft">Только владелец</span>
</div>
<div class="author-book-workspace__steps">
<div class="author-book-workspace__step"><strong>1. Название книги</strong><span>Указано</span></div>
<div class="author-book-workspace__step"><strong>2. Бесплатная глава</strong>
<span>{chapter_hint}</span><a href="/me/books/{}/chapters/new">Создать главу</a></div>
<div class="author-book-workspace__step"><strong>3. Описание</strong>
<span>Проверьте перед публикацией</span><a href="/me/books/{}/description">Проверить описание</a></div>
</div>
<p class="author-book-workspace__hint">Состояние регистрации и возможность публикации проверяются на сервере. Здесь показаны только доступные сведения.</p>
</section>"#,
            book.id, book.id
        )
    };
    let path = format!("/me/books/{}", book.id);
    let body = include_str!("../../templates/author_book_workspace.html")
        .replace(
            "<!--ACCOUNT_NAVIGATION-->",
            &crate::pages::account_navigation(&path, csrf),
        )
        .replace("<!--BOOK_ID-->", &book.id.to_string())
        .replace("<!--BOOK_TITLE-->", &escape_html(&book.title))
        .replace("<!--COVER_PREVIEW-->", &cover_preview)
        .replace(
            "<!--COVER_PICKER_SCRIPT-->",
            if uploads_enabled {
                r#"<script src="/assets/cover-picker.js" defer></script>"#
            } else {
                ""
            },
        )
        .replace("<!--PREPARATION_PANEL-->", &preparation_panel)
        .replace(
            "<!--STATE_CLASS-->",
            if published {
                "is-published"
            } else {
                "is-draft"
            },
        )
        .replace("<!--BOOK_STATE-->", state)
        .replace("<!--STATE_NOTE-->", note)
        .replace("<!--PUBLICATION_ACTION-->", &publication)
        .replace("<!--CHAPTER_COUNT-->", &chapters.len().to_string())
        .replace(
            "<!--CHAPTER_LIST-->",
            &chapter_list(
                book.id,
                published,
                chapters,
                paid_editor_enabled,
                next,
                has_previous_page,
            ),
        )
        .replace("<!--IMPORT_ACTION-->", &import)
        .replace("<!--AGE_SETTINGS_LINK-->", &age_link)
        .replace("<!--EXTRA_PANELS-->", &extras);
    layout(&book.title, "Управление своей книгой", &body)
}

/// Render one upload entry at the cover, with the existing multipart/CSRF
/// contract. Only the authoritative public slot is shown; a pending job
/// must neither hide an older approved public cover nor expose private bytes.
fn workspace_cover(
    book: &OwnedBook,
    csrf: &str,
    uploads_enabled: bool,
    latest_job: Option<&str>,
    current_public_cover: bool,
) -> String {
    let image = if current_public_cover {
        format!(
            r#"<img class="book-cover-picker__image" src="/covers/{}/main.webp" alt="Обложка книги «{}»" data-cover-picker-image>"#,
            book.id,
            escape_html(&book.title)
        )
    } else {
        r#"<img class="book-cover-picker__image" alt="Предпросмотр обложки" data-cover-picker-image hidden>"#.to_owned()
    };
    let hidden = if current_public_cover { "hidden" } else { "" };
    if !uploads_enabled {
        return if current_public_cover {
            format!(r#"<div class="author-book-workspace__cover">{image}</div>"#)
        } else {
            r#"<div class="author-book-workspace__cover"><div class="author-book-workspace__cover-placeholder" role="img" aria-label="Обложка книги"><span aria-hidden="true">▤</span><small>Обложка книги</small></div></div>"#.to_owned()
        };
    }
    let label = if current_public_cover
        || matches!(latest_job, Some("moderation_approved" | "moderation_legacy"))
    {
        "Заменить обложку"
    } else {
        "Добавить обложку"
    };
    format!(
        r#"<form class="author-book-workspace__cover-form" method="post" action="/me/books/{}/cover?return_to=book" enctype="multipart/form-data" data-cover-slots-form>
<input type="hidden" name="csrf_token" value="{}">
<label class="book-cover-picker" data-cover-picker>
<input class="book-cover-picker__input" type="file" name="cover" accept="image/jpeg,image/png,image/webp" aria-label="{label}" data-cover-picker-input required>
<span class="book-cover-picker__frame author-book-workspace__cover">{image}
<span class="book-cover-picker__placeholder author-book-workspace__cover-placeholder" data-cover-picker-placeholder {hidden}><span aria-hidden="true">+</span><small>{label}</small></span>
<span class="book-cover-picker__change">{label}</span></span>
<small class="author-book-workspace__cover-filename" data-cover-picker-filename></small>
<span class="book-cover-picker__error" role="alert" data-cover-picker-error></span>
</label>
<button type="submit" class="ui-button ui-button--ghost author-book-workspace__cover-submit">Загрузить</button>
<small class="author-book-workspace__cover-status" role="status">{}</small>
</form>"#,
        book.id,
        escape_html(csrf),
        cover_status(latest_job),
    )
}

fn chapter_list(
    book: i64,
    published: bool,
    chapters: &[OwnedChapterSummary],
    paid_editor: bool,
    next: Option<OwnedChapterCursor>,
    has_previous: bool,
) -> String {
    let mut out = String::new();
    if chapters.is_empty() {
        let message = if has_previous {
            "На этой странице нет глав."
        } else {
            "В этой книге пока нет глав."
        };
        write!(out, "<p class=\"author-workspace__empty\">{message}</p>").expect("write String");
    } else {
        out.push_str("<ol class=\"author-chapter-list\">");
        for chapter in chapters {
            let pending = published && !chapter.published;
            let (access, state) = (
                match chapter.access {
                    ChapterAccess::Free => "Бесплатная",
                    ChapterAccess::Paid => "Платная",
                },
                if pending {
                    "Черновик (не виден читателям)"
                } else if !published {
                    ""
                } else {
                    "Редакция выпущена"
                },
            );
            let state_html = if state.is_empty() {
                String::new()
            } else {
                format!("<span>{state}</span>")
            };
            write!(out, "<li class=\"author-chapter-row\"><span class=\"author-chapter-row__number\">№{}</span><div class=\"author-chapter-row__copy\"><h3>{}</h3><p><span>{access}</span>{state_html}</p></div><div class=\"author-chapter-row__actions\">", chapter.number, escape_html(&chapter.title)).expect("write String");
            if chapter.access == ChapterAccess::Free
                || (chapter.access == ChapterAccess::Paid && chapter.published && paid_editor)
            {
                write!(out, "<a class=\"ui-button ui-button--ghost\" href=\"/me/books/{book}/chapters/{}/edit\">Редактировать</a>", chapter.id).expect("write String");
            }
            if pending && chapter.access == ChapterAccess::Free {
                write!(out, "<a class=\"ui-button ui-button--ghost\" href=\"/me/books/{book}/chapters/{}/release\">Выпустить главу</a>", chapter.id).expect("write String");
            }
            out.push_str("</div></li>");
        }
        out.push_str("</ol>");
    }
    if has_previous || next.is_some() {
        out.push_str("<nav class=\"chapter-toc__more\" aria-label=\"Страницы глав\">");
        if has_previous {
            write!(out, "<a class=\"ui-button ui-button--ghost\" href=\"/me/books/{book}\">К первым главам</a>").expect("write String");
        }
        if let Some(cursor) = next {
            write!(out, "<a class=\"ui-button ui-button--ghost\" href=\"/me/books/{book}?after={}:{}\">Следующие главы</a>", cursor.number, cursor.id).expect("write String");
        }
        out.push_str("</nav>");
    }
    out
}
