//! BOOK-04 / B-12: the same public URL gains a private, bounded owner TOC.
use super::FollowBookControl;
use crate::{book_detail_toc::BookReadState, pages::escape_html, TocQuery};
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
    read_state: &BookReadState,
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
        true,
        read_state,
    );
    Ok(format!("{before}{items}{after}"))
}

pub(super) fn render(
    book: u64,
    page: OwnerTocPage,
    limit: u16,
    has_previous: bool,
    paid_editor: bool,
    allow_release: bool,
    read_state: &BookReadState,
) -> String {
    render_scoped(
        book,
        page,
        limit,
        has_previous,
        Some((paid_editor, allow_release)),
        read_state,
    )
}

/// Closed participant TOC reuses the same row/status renderer without
/// owner selection, editor, properties, release, or reader capabilities.
pub(super) fn render_participant(
    book: u64,
    page: OwnerTocPage,
    limit: u16,
    has_previous: bool,
) -> String {
    render_scoped(
        book,
        page,
        limit,
        has_previous,
        None,
        &BookReadState::default(),
    )
}

fn render_scoped(
    book: u64,
    page: OwnerTocPage,
    limit: u16,
    has_previous: bool,
    owner_actions: Option<(bool, bool)>,
    read_state: &BookReadState,
) -> String {
    let owner = owner_actions.is_some();
    let (paid_editor, allow_release) = owner_actions.unwrap_or_default();
    let mut out = if owner {
        format!(
            "<form class=\"owner-toc-mode owner-toc-toolbar\" id=\"owner-toc-selection\" method=\"get\" action=\"/me/books/{book}/settings/chapter-order\"><button class=\"ui-button ui-button--ghost ui-button--small\" type=\"submit\">Групповые действия</button></form>"
        )
    } else {
        String::new()
    };
    if page.chapters.is_empty() {
        out.push_str("<p class=\"empty-state\">На этой странице нет глав.</p>");
    } else {
        out.push_str("<ol class=\"chapter-toc__list owner-toc-list\">");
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
            let editable =
                owner && (!paid || ((chapter.published || entry.republishing) && paid_editor));
            let read_href = if !owner {
                None
            } else if paid {
                read_state
                    .purchase_id(id)
                    .filter(|_| entry.reader_visible || entry.republishing)
                    .map(|purchase| format!("/read/paid/{id}?purchase_id={purchase}"))
            } else if entry.reader_visible {
                Some(format!("/reader/{id}"))
            } else {
                None
            };
            let row_class = if owner {
                format!("{row_class} owner-toc-row")
            } else {
                row_class.to_owned()
            };
            write!(out, r#"<li class="{row_class}""#).expect("String");
            if owner && entry.reader_visible {
                write!(out, r#" data-book-detail-chapter="{id}""#).expect("String");
                if read_state.completed(id) {
                    out.push_str(r#" data-book-detail-completed="true""#);
                }
            }
            out.push('>');
            if owner {
                write!(
                    out,
                    r#"<label class="owner-toc-select"><input form="owner-toc-selection" name="toc_chapter" type="checkbox" value="{}" aria-label="Выбрать главу {}"></label>"#,
                    chapter.number, chapter.number
                )
                .expect("String");
            }
            write!(
                out,
                r#"<span class="book-detail-v14__number">{}</span><div class="owner-toc-title">"#,
                chapter.number
            )
            .expect("String");
            if editable {
                write!(
                    out,
                    r#"<a class="book-detail-v14__chapter-name" href="/me/books/{book}/chapters/{id}/edit" aria-label="Редактировать главу {}">{title}</a>"#,
                    chapter.number
                )
                .expect("String");
            } else {
                write!(
                    out,
                    r#"<span class="book-detail-v14__chapter-name">{title}</span>"#
                )
                .expect("String");
            }
            // Only draft, scheduling and visibility information is displayed.
            // No redundant free/paid badges, lock icon or implied entitlement.
            if let Some(date) = &entry.queue_date_moscow {
                write!(
                    out,
                    r#"<span class="owner-toc-status">В отложке: {} МСК (расчёт)</span>"#,
                    escape_html(date)
                )
                .expect("String");
            } else if entry.republishing || entry.in_delayed_queue {
                out.push_str(r#"<span class="owner-toc-status">В отложке</span>"#);
            } else if let Some(utc) = &entry.scheduled_utc {
                let status = if entry.schedule_claimed {
                    "Выпускается"
                } else {
                    "Отложена"
                };
                write!(
                    out,
                    r#"<span class="owner-toc-status">{status}: {} UTC</span>"#,
                    escape_html(utc)
                )
                .expect("String");
            } else if !entry.reader_visible {
                let status = if chapter.published {
                    "Недоступна читателям"
                } else {
                    "Черновик"
                };
                write!(out, r#"<span class="owner-toc-status">{status}</span>"#).expect("String");
            }
            out.push_str("</div>");
            if !owner {
                out.push_str("</li>");
                continue;
            }
            out.push_str(r#"<div class="owner-toc-actions">"#);
            if editable {
                // Both entry points use the existing owner-authorized editor;
                // frozen paid metadata and optimistic revision rules stay intact.
                write!(
                    out,
                    r#"<a class="ui-button ui-button--ghost ui-button--small owner-toc-properties" href="/me/books/{book}/chapters/{id}/edit#chapter-properties" title="Свойства главы" aria-label="Свойства главы {}"><span aria-hidden="true">✎</span></a>"#,
                    chapter.number
                )
                .expect("String");
            }
            if let Some(href) = read_href {
                write!(
                    out,
                    r#"<a class="ui-button ui-button--ghost ui-button--small book-detail-v14__read" href="{}" aria-label="Читать главу {}">Читать</a>"#,
                    escape_html(&href),
                    chapter.number
                )
                .expect("String");
            }
            if allow_release && !paid && !chapter.published && !entry.republishing {
                let label = if entry.scheduled_utc.is_some() {
                    "Управлять отложкой"
                } else {
                    "Выпустить главу"
                };
                write!(out, r#"<a class="ui-button ui-button--ghost ui-button--small owner-toc-release" href="/me/books/{book}/chapters/{id}/release">{label}</a>"#)
                    .expect("String");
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
    fn compact_owner_rows_separate_edit_properties_and_authorized_reading() {
        use tor_books::services::{author_toc::OwnerTocChapter, authoring::OwnedChapterSummary};
        use tor_commerce::repositories::entitlements::ReadablePurchaseLink;

        let chapters = [
            (11, ChapterAccess::Free, true),
            (12, ChapterAccess::Free, false),
            (13, ChapterAccess::Paid, true),
            (14, ChapterAccess::Paid, true),
        ]
        .into_iter()
        .map(|(id, access, published)| OwnerTocChapter {
            chapter: OwnedChapterSummary {
                id,
                number: id as i32,
                title: format!("Глава {id} <текст>"),
                access,
                published,
            },
            reader_visible: published,
            republishing: false,
            scheduled_utc: None,
            schedule_claimed: false,
            in_delayed_queue: id == 12,
            queue_date_moscow: (id == 12).then(|| "01.01.2027 09:00".to_owned()),
        })
        .collect();
        let state = BookReadState::new(
            vec![11],
            vec![ReadablePurchaseLink {
                chapter_id: 14,
                purchase_id: 41,
            }],
        );
        let html = render(
            7,
            OwnerTocPage {
                chapters,
                next: None,
                display_order_revision: 0,
            },
            100,
            false,
            true,
            true,
            &state,
        );
        assert!(html.contains("href=\"/me/books/7/chapters/11/edit\""));
        assert!(html.contains("href=\"/me/books/7/chapters/11/edit#chapter-properties\""));
        assert!(html.contains("href=\"/reader/11\""));
        assert!(!html.contains("href=\"/reader/12\""));
        assert!(!html.contains("href=\"/reader/13\""));
        assert!(!html.contains("href=\"/read/paid/13"));
        assert!(html.contains("href=\"/read/paid/14?purchase_id=41\""));
        assert_eq!(html.matches("book-detail-v14__read").count(), 2);
        assert!(html.contains("В отложке: 01.01.2027 09:00 МСК (расчёт)"));
        assert_eq!(html.matches("Групповые действия").count(), 1);
        assert_eq!(html.matches("id=\"owner-toc-selection\"").count(), 1);
        for obsolete in [
            "Управление главами",
            "Вид читателя",
            "Черновики и отложенные главы",
            "Отметьте главы",
            "К действиям с выбранными главами",
            "Действия с группой глав",
            "Черновик (не виден читателям)",
        ] {
            assert!(!html.contains(obsolete), "{obsolete}");
        }
        assert!(html.contains("&lt;текст&gt;"));
        assert!(!html.contains("<текст>"));
        assert_eq!(html.matches("data-book-detail-completed").count(), 1);
    }

    #[test]
    fn participant_toc_uses_same_pagination_without_reader_or_owner_grants() {
        use tor_books::services::{author_toc::OwnerTocChapter, authoring::OwnedChapterSummary};
        let page = OwnerTocPage {
            chapters: vec![OwnerTocChapter {
                chapter: OwnedChapterSummary {
                    id: 17,
                    number: 2,
                    title: "Закрытая <глава>".into(),
                    access: ChapterAccess::Paid,
                    published: true,
                },
                reader_visible: true,
                republishing: true,
                scheduled_utc: None,
                schedule_claimed: false,
                in_delayed_queue: true,
                queue_date_moscow: None,
            }],
            next: Some(OwnedChapterCursor { number: 2, id: 17 }),
            display_order_revision: 3,
        };
        let html = render_participant(7, page, 25, true);
        assert!(html.contains("Закрытая &lt;глава&gt;"));
        assert!(html.contains("В отложке"));
        assert!(html.contains("Следующие главы"));
        assert!(html.contains("К первым главам"));
        for forbidden in [
            "/me/books/",
            "/reader/",
            "/read/paid/",
            "owner-toc-select",
            "data-book-detail-chapter",
            "Групповые действия",
        ] {
            assert!(!html.contains(forbidden), "{forbidden}");
        }
    }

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
