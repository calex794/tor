//! H-09/S023: shared owner importer shell and the local preview.
use super::{escape_html, layout, Html};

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
    let html = include_str!("../../templates/author_import_chapters.html")
        .replace("<!--ACCOUNT_NAVIGATION-->", &navigation)
        .replace("<!--BOOK_ID-->", &book_id.to_string())
        .replace("<!--CSRF_TOKEN-->", &escape_html(csrf))
        .replace("<!--COMMAND_KEY-->", &escape_html(command_key))
        .replace(
            "<!--FILE_PICKER_TRIGGER-->",
            &include_str!("../../templates/file_picker_trigger.html")
                .replace("<!--FILE_INPUT_ID-->", "chapter-import-file"),
        )
        .replace("<!--IMPORT_MODE_HINT-->", hint)
        .replace("<!--PUBLICATION_OPTION-->", publication_option)
        .replace("<!--CONFIRMATION_HINT-->", confirmation_hint)
        .replace(
            "<!--LOCAL_PREVIEW_ATTR-->",
            if local_preview {
                " data-local-preview=\"true\""
            } else {
                ""
            },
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
            "<!--LOCAL_FILE_ERROR-->",
            if local_preview {
                r#"<p id="import-local-file-error" role="alert" hidden></p>"#
            } else {
                ""
            },
        )
        .replace(
            "<!--LOCAL_FILE_ERROR_REF-->",
            if local_preview { " import-local-file-error" } else { "" },
        )
        .replace(
            "<!--LOCAL_PREVIEW_PATTERN-->",
            if local_preview {
                include_str!("../../templates/chapter_import_local_pattern.html")
            } else {
                ""
            },
        )
        .replace(
            "<!--IMPORT_ENCODING_HINT-->",
            if local_preview {
                "TXT обрабатывается в браузере. Текст не отправляется на сервер при проверке."
            } else {
                "Для TXT и MD поддерживаются UTF-8 и Windows-1251, включая файлы внутри ZIP. Для DOCX кодировка не требуется."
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
                include_str!("../../templates/chapter_import_local_preview.html")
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
