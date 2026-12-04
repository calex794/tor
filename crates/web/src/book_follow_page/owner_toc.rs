//! Private owner TOC on the existing public book page, without another route.
use super::FollowBookControl;
use crate::pages::escape_html;
use axum::{
    extract::Query,
    http::{StatusCode, Uri},
};
use serde::Deserialize;
use std::fmt::Write;
use tor_books::{
    repositories::postgres::PgAuthoring,
    services::authoring::{AuthorError, ChapterAccess, OwnedChapterCursor, OwnedChapterPage},
};

pub(super) const BEGIN: &str = "<!--BOOK_TOC_BEGIN-->";
pub(super) const END: &str = "<!--BOOK_TOC_END-->";

#[derive(Default, Deserialize)]
struct OwnerQuery {
    view: Option<String>,
    author_after: Option<String>,
    after: Option<String>,
    limit: Option<u16>,
}

impl OwnerQuery {
    fn enabled(&self) -> bool {
        match self.view.as_deref() {
            Some("reader") => false,
            Some("author") => true,
            _ => self.after.is_none() && self.limit.is_none(),
        }
    }

    fn cursor(&self) -> Result<Option<OwnedChapterCursor>, StatusCode> {
        let Some(raw) = self.author_after.as_deref() else {
            return Ok(None);
        };
        let invalid = StatusCode::BAD_REQUEST;
        let (number, id) = raw.split_once(':').ok_or(invalid)?;
        if number.is_empty()
            || id.is_empty()
            || !number.bytes().all(|b| b.is_ascii_digit())
            || !id.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(invalid);
        }
        let number = number.parse::<i32>().map_err(|_| invalid)?;
        let id = id.parse::<i64>().map_err(|_| invalid)?;
        if number <= 0 || id <= 0 {
            return Err(invalid);
        }
        Ok(Some(OwnedChapterCursor { number, id }))
    }
}

fn author_error(error: AuthorError) -> StatusCode {
    match error {
        AuthorError::Missing | AuthorError::Forbidden => StatusCode::NOT_FOUND,
        AuthorError::Invalid => StatusCode::BAD_REQUEST,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    }
}

/// Called only after the existing live owner/session lookup and public gate.
/// The metadata query rechecks book ownership; neither body nor paid grants
/// are loaded. The caller always emits a private, non-cacheable response.
pub(super) async fn attach(
    control: &FollowBookControl,
    actor: i64,
    book: u64,
    uri: &Uri,
    mut html: String,
) -> Result<String, StatusCode> {
    let query = Query::<OwnerQuery>::try_from_uri(uri)
        .map_err(|_| StatusCode::BAD_REQUEST)?
        .0;
    if !query.enabled() {
        return Ok(html);
    }
    let Some(start) = html.find(BEGIN) else {
        return Ok(html);
    };
    let end = html[start..]
        .find(END)
        .map(|offset| start + offset + END.len())
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let cursor = query.cursor()?;
    let book = i64::try_from(book).map_err(|_| StatusCode::NOT_FOUND)?;
    let repository = PgAuthoring::new(control.accounts.pool().clone());
    let page = repository
        .list_owned_chapters_page(actor, book, cursor)
        .await
        .map_err(author_error)?;
    let ids: Vec<_> = page.chapters.iter().map(|chapter| chapter.id).collect();
    let schedules = repository
        .owned_toc_schedules(actor, book, &ids)
        .await
        .map_err(author_error)?;
    html.replace_range(
        start..end,
        &render(
            book,
            &page,
            &schedules,
            cursor.is_some(),
            control.paid_author_available,
        ),
    );
    Ok(html)
}

fn render(
    book: i64,
    page: &OwnedChapterPage,
    schedules: &[(i64, String)],
    has_previous: bool,
    paid_editor: bool,
) -> String {
    let mut html = format!(
        "<section class=\"book-section-card chapter-toc\" id=\"chapters\" aria-labelledby=\"toc-title\">\
         <p class=\"book-section-card__kicker\">Управление главами</p>\
         <h2 class=\"book-section-card__title\" id=\"toc-title\">Главы книги</h2>\
         <p>Показаны все доступные вам главы, включая черновики.</p>\
         <a class=\"ui-button ui-button--ghost ui-button--small\" href=\"/books/{book}?view=reader#chapters\">Публичное оглавление</a>"
    );
    if page.chapters.is_empty() {
        html.push_str("<p class=\"empty-state\">На этой странице нет глав.</p>");
    } else {
        html.push_str("<ol class=\"chapter-toc__list\">");
        for chapter in &page.chapters {
            let id = chapter.id;
            let number = chapter.number;
            let title = escape_html(&chapter.title);
            let paid = chapter.access == ChapterAccess::Paid;
            let access = if paid { "Платная" } else { "Бесплатная" };
            html.push_str("<li class=\"chapter-toc__item\">");
            if chapter.published {
                write!(html, "<a href=\"/reader/{id}\">Глава {number}. {title}</a>")
                    .expect("write String");
            } else {
                write!(html, "<span>Глава {number}. {title}</span>").expect("write String");
            }
            write!(html, "<span class=\"chapter-toc__badge\">{access}</span>")
                .expect("write String");
            if chapter.published {
                html.push_str("<span class=\"chapter-toc__badge\">Опубликована</span>");
            } else if let Some((_, utc)) = schedules.iter().find(|(chapter_id, _)| *chapter_id == id) {
                write!(html, "<span class=\"chapter-toc__badge\">Отложена до {} UTC</span>", escape_html(utc)).expect("write String");
            } else {
                html.push_str("<span class=\"chapter-toc__badge\">Черновик (не виден читателям)</span>");
            }
            if !paid || (chapter.published && paid_editor) {
                write!(html, "<a class=\"ui-button ui-button--ghost ui-button--small\" href=\"/me/books/{book}/chapters/{id}/edit\">Редактировать</a>").expect("write String");
            }
            if !paid && !chapter.published {
                write!(html, "<a class=\"ui-button ui-button--ghost ui-button--small\" href=\"/me/books/{book}/chapters/{id}/release\">Публикация и отложка</a>").expect("write String");
            }
            html.push_str("</li>");
        }
        html.push_str("</ol>");
    }
    if has_previous || page.next.is_some() {
        html.push_str("<nav class=\"chapter-toc__more\" aria-label=\"Страницы глав\">");
        if has_previous {
            write!(html, "<a class=\"button button--small\" href=\"/books/{book}?view=author#chapters\">К первым главам</a>").expect("write String");
        }
        if let Some(next) = page.next {
            write!(html, "<a class=\"button button--small\" href=\"/books/{book}?view=author&amp;author_after={}:{}#chapters\">Следующие главы</a>", next.number, next.id).expect("write String");
        }
        html.push_str("</nav>");
    }
    html.push_str("</section>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;
    use tor_books::services::authoring::OwnedChapterSummary;

    #[test]
    fn private_toc_escapes_titles_and_only_links_published_chapters_to_reader() {
        let page = OwnedChapterPage {
            chapters: vec![
                OwnedChapterSummary {
                    id: 1,
                    number: 1,
                    title: "Public".into(),
                    access: ChapterAccess::Paid,
                    published: true,
                },
                OwnedChapterSummary {
                    id: 2,
                    number: 2,
                    title: "<private>".into(),
                    access: ChapterAccess::Free,
                    published: false,
                },
            ],
            next: Some(OwnedChapterCursor { number: 2, id: 2 }),
        };
        let html = render(77, &page, &[(2, "2027-01-01 10:00".into())], false, false);
        assert!(html.contains("href=\"/reader/1\""));
        assert!(!html.contains("href=\"/reader/2\""));
        assert!(!html.contains("chapters/1/edit"));
        assert!(html.contains("chapters/2/edit"));
        assert!(html.contains("chapters/2/release"));
        assert!(html.contains("&lt;private&gt;"));
        assert!(html.contains("Отложена до 2027-01-01 10:00 UTC"));
        assert!(html.contains("author_after=2:2"));
    }
}
