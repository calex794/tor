//! Private, account-only reader UI. No client-side or inferred access grants.
use super::{escape_html, reader_shell};
use axum::response::Html;
use std::fmt::Write;
use tor_discussions::services::chapter_comments::ChapterCommentPage;
use tor_reading::services::continuation_demand::DemandState;
use tor_reading::services::progress::{
    reader_blocks, valid_text_place, ReadingPlace, SavedPlaceState,
};

/// Account-only reading: the browser can save a deterministic point in an
/// immutable, currently published, free chapter without requiring JavaScript.
#[allow(dead_code)]
pub fn private_reader(
    chapter_id: u64,
    chapter: &tor_reading::services::PublicChapterPage,
    csrf: &str,
    saved: SavedPlaceState,
    expected_revision: i64,
    completed: bool,
) -> Html<String> {
    private_reader_with_demand(
        chapter_id,
        chapter,
        csrf,
        saved,
        expected_revision,
        completed,
        None,
    )
}

pub fn private_reader_with_demand(
    chapter_id: u64,
    chapter: &tor_reading::services::PublicChapterPage,
    csrf: &str,
    saved: SavedPlaceState,
    expected_revision: i64,
    completed: bool,
    demand: Option<DemandState>,
) -> Html<String> {
    private_reader_with_options(
        chapter_id,
        chapter,
        csrf,
        saved,
        expected_revision,
        completed,
        PrivateReaderOptions {
            demand,
            issue: None,
            comments: None,
        },
    )
}

pub struct PrivateReaderOptions<'a> {
    pub demand: Option<DemandState>,
    pub issue: Option<&'a str>,
    pub comments: Option<&'a ChapterCommentPage>,
}

pub fn private_reader_with_options(
    chapter_id: u64,
    chapter: &tor_reading::services::PublicChapterPage,
    csrf: &str,
    saved: SavedPlaceState,
    expected_revision: i64,
    completed: bool,
    options: PrivateReaderOptions<'_>,
) -> Html<String> {
    private_reader_with_transport(
        chapter_id,
        (chapter, false),
        csrf,
        saved,
        expected_revision,
        completed,
        options,
    )
}

pub(crate) fn private_reader_with_transport(
    chapter_id: u64,
    (chapter, requires_same_origin): (&tor_reading::services::PublicChapterPage, bool),
    csrf: &str,
    saved: SavedPlaceState,
    expected_revision: i64,
    completed: bool,
    options: PrivateReaderOptions<'_>,
) -> Html<String> {
    let demand = options.demand;
    let discussion = super::reader_free_comments::panel(
        Some(chapter_id),
        chapter.version_id,
        Some(csrf),
        options.comments,
        None,
        &chapter.body_markdown,
    );
    let issue_feedback = match options.issue {
        Some("sent") => {
            "<p class=\"reader-issue-feedback\" role=\"status\">Сообщение об ошибке отправлено автору.</p>"
        }
        Some("repeat") => {
            "<p class=\"reader-issue-feedback\" role=\"status\">Такое сообщение уже было отправлено автору.</p>"
        }
        _ => "",
    };
    let blocks = reader_blocks(&chapter.body_markdown);
    // Do not infer completion from a GET or from a saved paragraph marker.
    // Only the final non-blank server-parsed block offers the explicit action.
    let finish = blocks
        .iter()
        .enumerate()
        .rev()
        .find(|(_, text)| !text.trim().is_empty())
        .and_then(|(index, text)| {
            let place = ReadingPlace {
                block_index: i32::try_from(index + 1).ok()?,
                char_offset: i32::try_from(text.encode_utf16().count()).ok()?,
            };
            valid_text_place(place, &blocks).ok().map(|()| place)
        });
    let complete_form = if completed {
        "<p class=\"reader-complete\" role=\"status\">Глава уже отмечена прочитанной. <a class=\"text-link\" href=\"/me/rankings\">Мои рейтинги</a></p>"
            .to_owned()
    } else {
        finish.map_or_else(String::new, |place| {
            format!(
                r#"<div class="reader-complete">
              <form method="post" action="/read/{chapter_id}/complete">
                <input type="hidden" name="csrf_token" value="{csrf}">
                <input type="hidden" name="version_id" value="{version_id}">
                <input type="hidden" name="block_index" value="{block_index}">
                <input type="hidden" name="char_offset" value="{char_offset}">
                <input type="hidden" name="expected_revision" value="{expected_revision}">
                <button type="submit" class="reader-finish">Глава прочитана</button>
              </form>
            </div>"#,
                csrf = escape_html(csrf),
                version_id = chapter.version_id,
                block_index = place.block_index,
                char_offset = place.char_offset,
            )
        })
    };
    let demand_panel = match demand {
        Some(DemandState::Ready) => format!(
            r#"<section class="reader-continuation" id="continuation">
               <h2>Ждёте следующую главу?</h2>
               <p>Сообщите автору, что хотите продолжения. Это не покупка и не обещание срока.</p>
               <form method="post" action="/read/{chapter_id}/want-continuation">
                 <input type="hidden" name="csrf_token" value="{}">
                 <button class="ui-button ui-button--primary" type="submit">Хочу продолжение</button>
               </form></section>"#,
            escape_html(csrf)
        ),
        Some(DemandState::Recorded) =>
            "<section class=\"reader-continuation\" id=\"continuation\" role=\"status\">Вы уже сообщили автору, что ждёте продолжения.</section>".to_owned(),
        Some(DemandState::NotEligible) | None => String::new(),
    };
    let mut sections = String::new();
    let mut choices = String::new();
    for (index, source) in blocks.iter().enumerate() {
        let block_index = index + 1;
        let markdown = tor_reading::domain::renderer::render(source);
        write!(
            sections,
            r#"<section class="reader-piece" id="p-{block_index}">
                 <div class="reader-piece__text reader-markdown">{markdown}</div>
               </section>"#
        )
        .expect("write reader block");
        // This select is only visible without JS. Keep a single POST form
        // and a short, escaped cue instead of repeating CSRF in every piece.
        let cue: String = source.trim().chars().take(32).collect();
        write!(
            choices,
            r#"<option value="{block_index}">{block_index}. {}</option>"#,
            escape_html(&cue)
        )
        .expect("write bookmark choice");
    }
    let s3 = cfg!(feature = "s3-free") && chapter.body_markdown.is_empty();
    let s3_attributes = if s3 {
        let pack_reader = std::env::var("TOR_FREE_PACK_READER_ENABLED").as_deref() == Ok("1");
        let source = if pack_reader {
            "free-source"
        } else {
            "free-grant?format=source"
        };
        sections=format!("<p role=\"status\">Загружаем текст главы…</p><noscript><a href=\"/api/v1/chapters/{chapter_id}/{source}\">Открыть текст без JavaScript</a></noscript><script defer src=\"/assets/free-s3-reader.js\"></script>");
        let pack_attr = if pack_reader {
            " data-free-pack-reader=\"1\""
        } else {
            ""
        };
        let same_origin_attr = if requires_same_origin {
            " data-free-same-origin=\"1\""
        } else {
            ""
        };
        format!("id=\"chapter-text\" data-free-s3-chapter=\"{chapter_id}\" data-free-s3-version=\"{}\" data-free-s3-csrf=\"{}\" data-free-private-revision=\"{expected_revision}\" data-free-private-completed=\"{completed}\"{pack_attr}{same_origin_attr}",chapter.version_id,escape_html(csrf))
    } else if !chapter.body_markdown.trim().is_empty() {
        let manifest =
            super::reader_free::progress_attributes(&blocks, chapter_id, chapter.version_id, csrf);
        format!(
            "id=\"chapter-text\" data-flow-private-csrf=\"{}\" data-free-piece-offsets=\"1\" {manifest}",
            escape_html(csrf)
        )
    } else {
        String::new()
    };
    let bookmark = if !s3 && !chapter.body_markdown.trim().is_empty() {
        format!(
            r#"<form method="post" action="/read/{chapter_id}/place" data-reader-bookmark>
                 <input type="hidden" name="csrf_token" value="{}">
                 <input type="hidden" name="version_id" value="{}">
                 <label>Место чтения <select name="block_index">{choices}</select></label>
                 <input type="hidden" name="char_offset" value="0">
                 <button class="reader-save-button" type="submit">Сохранить место здесь</button>
               </form>"#,
            escape_html(csrf),
            chapter.version_id
        )
    } else {
        String::new()
    };
    let saved_link = match saved {
        SavedPlaceState::Current(p) if s3 || valid_text_place(p, &blocks).is_ok() => format!(
            r##"<noscript><a class="reader-resume__link" href="#p-{}">Перейти к сохранённому месту</a></noscript>"##,
            p.block_index
        ),
        SavedPlaceState::PreviousVersion => concat!(
            "Глава обновлена. Сохранённое место относится к предыдущей версии. ",
            "Прочитайте новую версию и сохраните место заново."
        )
        .to_owned(),
        _ => String::new(),
    };
    let prev = chapter
        .previous_chapter_id
        .map(|id| {
            format!(
                r#"<a rel="prev" href="/read/{id}" aria-label="Предыдущая глава">Предыдущая</a>"#
            )
        })
        .unwrap_or_default();
    let next = chapter
        .next_chapter_id
        .map(|id| {
            if chapter.next_chapter_is_paid {
                format!(r#"<a rel="next" href="/reader/{id}" aria-label="Следующая глава — платная">Следующая</a>"#)
            } else {
                format!(r#"<a rel="next" href="/read/{id}" aria-label="Следующая глава">Следующая</a>"#)
            }
        })
        .unwrap_or_default();
    let (top_nav, navigation) = reader_shell::navigation(&prev, &next, false);
    let controls =
        reader_shell::free_controls(chapter.book_id, Some(chapter_id), &chapter.book_title);
    let issue_open = if issue_feedback.is_empty() {
        ""
    } else {
        " open"
    };
    let book_finished_notice = if chapter.book_completed && chapter.next_chapter_id.is_none() {
        "<p class=\"reader-next-state\">Книга завершена. Новых глав не ожидается.</p>"
    } else {
        ""
    };
    let body = format!(
        r#"<section data-free-reader class="section reader-page reader-private reader-public" aria-labelledby="reader-title">
            {controls}
            <div class="container reader-width">
                <div class="reader-page__header">
                  <h1 class="reader-page__title" id="reader-title">{chapter_title}</h1>
                  <div class="reader-resume" role="status">{saved_link}</div>
                </div>
                {top_nav}
                <article {s3_attributes} class="chapter-content reader-private__content reader-markdown" aria-label="Текст главы">
                    {sections}
                </article>
                <p class="reader-free-progress__notice" data-free-progress-notice role="status" hidden></p>
                {bookmark}
                <div class="reader-end-actions">
                {complete_form}
                <div class="reader-actions">
                <p class="reader-page__thanks"><a class="text-link" href="/reader/{chapter_id}/thanks">Спасибо</a></p>
                <details class="reader-issues reader-free-issues" id="text-issues"{issue_open}>
                  <summary>Сообщить об ошибке</summary>
                  {issue_feedback}
                  <p>Выделите цитату в тексте и укажите правильный вариант.</p>
                  <form method="post" action="/read/{chapter_id}/text-issues">
                    <input type="hidden" name="csrf_token" value="{csrf}">
                    <input type="hidden" name="version_id" value="{version_id}">
                    <input type="hidden" name="block_index" id="issue-block">
                    <input type="hidden" name="selection_start" id="issue-start">
                    <input type="hidden" name="selection_end" id="issue-end">
                    <label>Цитата <textarea name="quote" id="issue-quote" maxlength="500" required></textarea></label>
                    <label>Предложение <textarea name="suggested_text" maxlength="1000" required></textarea></label>
                    <label>Тип ошибки <select name="issue_type">
                      <option value="typo">Опечатка</option><option value="formatting">Оформление</option>
                      <option value="broken_link">Ссылка</option><option value="factual">Факт</option>
                      <option value="continuity">Несогласованность</option><option value="other">Другое</option>
                    </select></label>
                    <button type="submit">Отправить автору</button>
                  </form>
                  <script defer src="/assets/text-issues.js"></script>
                </details>
                </div>
                </div>
                {demand_panel}
                {navigation}
                {book_finished_notice}
                {discussion}
                <p class="reader-page__return"><a class="text-link" href="/me/library">К моей библиотеке</a></p>
                <!--EDITORIAL_PROMOTION-->
                <!--READER_END_SHELF-->
            </div>
            <script src="/assets/free-reader.js" defer></script>
        </section>"#,
        version_id = chapter.version_id,
        csrf = escape_html(csrf),
        chapter_title = escape_html(&chapter.chapter_title)
    );
    reader_shell::render(
        &chapter.chapter_title,
        "Чтение с сохранением места в личной библиотеке.",
        &body,
    )
}
