//! BOOK-04 / B-12: the same public URL gains a private, bounded owner TOC.
use super::FollowBookControl;
use crate::{pages::escape_html, TocQuery};
use axum::http::{HeaderMap, StatusCode};
use std::fmt::Write;
use tor_accounts::services::security::session_token_digest;
use tor_books::{
    repositories::postgres::PgAuthoring,
    services::{
        author_toc::OwnerTocPage,
        authoring::{AuthorError, ChapterAccess, OwnedChapterCursor},
    },
};
use tor_reading::services::toc::TocCursor;

const START: &str = "<!--BOOK_TOC_ITEMS_START-->";
const END: &str = "<!--BOOK_TOC_ITEMS_END-->";

// Match String::replace's nonoverlapping semantics exactly. The usual page
// has at most one marker of each kind; keep its buffer instead of copying it.
fn strip_marker(mut html: String, marker: &str) -> String {
    let Some(start) = html.find(marker) else {
        return html;
    };
    let end = start + marker.len();
    if html[end..].contains(marker) {
        return html.replace(marker, "");
    }
    html.replace_range(start..end, "");
    html
}

pub(super) fn strip_markers(html: String) -> String {
    strip_marker(strip_marker(html, START), END)
}

pub(super) async fn decorate(
    control: &FollowBookControl,
    headers: &HeaderMap,
    book: u64,
    actor: i64,
    query: &TocQuery,
    html: String,
) -> Result<String, StatusCode> {
    let Some((before, rest)) = html.split_once(START) else {
        return Ok(strip_markers(html));
    };
    let Some((public_items, after)) = rest.split_once(END) else {
        return Ok(strip_markers(html));
    };
    if query.view.as_deref() == Some("reader") {
        let items = public_items.replace(
            &format!("href=\"/books/{book}?limit="),
            &format!("href=\"/books/{book}?view=reader&amp;limit="),
        );
        return Ok(format!(
            "{before}<p class=\"owner-toc-mode\"><a href=\"/books/{book}#chapters\">Вернуться к управлению главами</a></p>{items}{after}"
        ));
    }
    let token = control
        .cookies
        .session_token(headers)
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let cursor = query
        .after
        .as_deref()
        .map(|raw| {
            TocCursor::parse_at_revision(raw)
                .map(|(value, revision)| {
                    (
                        OwnedChapterCursor {
                            number: value.chapter_no,
                            id: value.chapter_id,
                        },
                        revision,
                    )
                })
                .ok_or(StatusCode::BAD_REQUEST)
        })
        .transpose()?;
    let limit = query.limit.unwrap_or(100);
    let book_id = i64::try_from(book).map_err(|_| StatusCode::NOT_FOUND)?;
    let page = PgAuthoring::new(control.accounts.pool().clone())
        .public_owner_toc_page(actor, book_id, &session_token_digest(&token), cursor, limit)
        .await
        .map_err(|error| match error {
            AuthorError::Invalid => StatusCode::BAD_REQUEST,
            AuthorError::Missing | AuthorError::Forbidden => StatusCode::NOT_FOUND,
            _ => StatusCode::SERVICE_UNAVAILABLE,
        })?;
    let items = render(
        book,
        page,
        limit,
        cursor.is_some(),
        control.paid_author_available,
    );
    Ok(format!("{before}{items}{after}"))
}

fn render(
    book: u64,
    page: OwnerTocPage,
    limit: u16,
    has_previous: bool,
    paid_editor: bool,
) -> String {
    let mut out = format!(
        "<div class=\"owner-toc-mode\"><strong>Управление главами</strong> <a href=\"/books/{book}?view=reader#chapters\">Вид читателя</a><p>Черновики и отложенные главы видны только владельцу.</p><p><a class=\"ui-button ui-button--ghost ui-button--small\" href=\"/me/books/{book}/settings/chapter-order\">Действия с группой глав</a></p></div>"
    );
    if page.chapters.is_empty() {
        out.push_str("<p class=\"empty-state\">На этой странице нет глав.</p>");
    } else {
        write!(
            out,
            "<form id=\"owner-toc-selection\" method=\"get\" action=\"/me/books/{book}/settings/chapter-order\"><p>Отметьте главы на этой странице, чтобы выбрать действие.</p><button class=\"ui-button ui-button--ghost ui-button--small\" type=\"submit\">К действиям с выбранными главами</button></form><ol class=\"chapter-toc__list owner-toc-list\">",
        )
        .expect("write String");
        for entry in &page.chapters {
            let chapter = &entry.chapter;
            let id = chapter.id;
            let title = escape_html(&chapter.title);
            let paid = chapter.access == ChapterAccess::Paid;
            let row_class = if paid {
                "chapter-toc__item chapter-toc__item--paid"
            } else {
                "chapter-toc__item"
            };
            let access = if paid {
                "Платная"
            } else {
                "Бесплатно"
            };
            write!(
                out,
                "<li class=\"{row_class}\"><div class=\"owner-toc-title\"><label><input form=\"owner-toc-selection\" name=\"toc_chapter\" type=\"checkbox\" value=\"{}\" aria-label=\"Выбрать главу {}\"> Выбрать</label>",
                chapter.number, chapter.number
            )
            .expect("write String");
            if entry.reader_visible {
                write!(
                    out,
                    "<a href=\"/reader/{id}\">Глава {}. {title}</a>",
                    chapter.number
                )
                .expect("write String");
            } else {
                write!(out, "<strong>Глава {}. {title}</strong>", chapter.number)
                    .expect("write String");
            }
            let badge_class = if paid {
                "chapter-toc__badge"
            } else {
                "chapter-toc__badge chapter-toc__badge--free"
            };
            write!(out, "<span class=\"{badge_class}\">{access}</span>").expect("write String");
            if let Some(utc) = &entry.scheduled_utc {
                let status = if entry.schedule_claimed {
                    "Выпускается"
                } else {
                    "Отложена"
                };
                write!(
                    out,
                    "<span class=\"chapter-toc__badge\">{status}: {} UTC</span>",
                    escape_html(utc)
                )
                .expect("write String");
            } else {
                let status = if entry.reader_visible {
                    "Опубликована"
                } else if chapter.published {
                    "Недоступна читателям"
                } else {
                    "Черновик (не виден читателям)"
                };
                write!(out, "<span class=\"chapter-toc__badge\">{status}</span>")
                    .expect("write String");
            }
            out.push_str("</div><div class=\"owner-toc-actions\">");
            if !paid || (chapter.published && paid_editor) {
                write!(out, "<a class=\"ui-button ui-button--ghost ui-button--small\" href=\"/me/books/{book}/chapters/{id}/edit\">Редактировать</a>")
                    .expect("write String");
            }
            if !paid && !chapter.published {
                let label = if entry.scheduled_utc.is_some() {
                    "Управлять отложкой"
                } else {
                    "Выпустить главу"
                };
                write!(out, "<a class=\"ui-button ui-button--ghost ui-button--small\" href=\"/me/books/{book}/chapters/{id}/release\">{label}</a>")
                    .expect("write String");
            }
            out.push_str("</div></li>");
        }
        out.push_str("</ol>");
    }
    let next = page.next.and_then(|cursor| {
        let id = u64::try_from(cursor.id).ok().filter(|id| *id > 0)?;
        Some(TocCursor::encode_at_revision(
            cursor.number,
            id,
            page.display_order_revision,
        ))
    });
    if has_previous || next.is_some() {
        out.push_str("<nav class=\"chapter-toc__more\" aria-label=\"Страницы оглавления автора\">");
        if has_previous {
            write!(out, "<a class=\"ui-button ui-button--ghost\" href=\"/books/{book}?limit={limit}#chapters\">К первым главам</a>")
                .expect("write String");
        }
        if let Some(token) = next {
            write!(out, "<a class=\"ui-button ui-button--ghost\" href=\"/books/{book}?limit={limit}&amp;after={token}#chapters\">Следующие главы</a>")
                .expect("write String");
        }
        out.push_str("</nav>");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_markers_preserves_sequential_replacement_semantics() {
        for html in [
            "plain text".to_owned(),
            format!("before{START}after"),
            format!("{START}{END}{START}{END}"),
            format!("<!--BOOK_TOC_ITEMS_{START}END-->"),
            format!("<!--BOOK_TOC_ITEMS_{END}START-->"),
            format!("{END}text{START}"),
        ] {
            let expected = html.replace(START, "").replace(END, "");
            assert_eq!(strip_markers(html), expected);
        }
    }
}
