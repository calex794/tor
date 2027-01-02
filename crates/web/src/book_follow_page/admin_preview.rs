//! Read-only administrative mode of the canonical Book V14 page.
//! Never reuse the owner actor, issue reader grants or attach public SEO/shelves.
use crate::{
    auth_cookies::private_response,
    pages::{self, escape_html},
    AppState, TocQuery,
};
use axum::{
    http::{HeaderMap, HeaderValue, StatusCode, Uri},
    response::Response,
};
use tor_accounts::{
    repositories::moderation_book_preview::AdminBookPreview,
    services::security::session_token_digest,
};
use tor_books::repositories::cover_slots::PgCoverSlots;

#[derive(Clone, Copy)]
pub(crate) struct AdministrativePreview;

fn status_response(status: StatusCode) -> Response {
    private_response(status, &[])
}

pub(super) async fn response(
    state: &AppState,
    headers: &HeaderMap,
    id: u64,
    uri: &Uri,
    query: &TocQuery,
) -> Option<Response> {
    // Reader mode retains the original reader-facing ACL and errors.
    if query.view.as_deref() == Some("reader") {
        return None;
    }
    let control = state.follow_control.as_ref()?;
    let token = control.cookies.session_token(headers)?;
    let digest = session_token_digest(&token);
    let book = i64::try_from(id).ok()?;
    let accounts = &control.accounts;
    let read = || async {
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            accounts.administrative_book_preview(&digest, book),
        )
        .await
    };
    let view = match read().await {
        Ok(Ok(Some(view))) => view,
        Ok(Ok(None)) => return None,
        _ => return Some(status_response(StatusCode::SERVICE_UNAVAILABLE)),
    };
    if query.limit.is_some_and(|limit| !(1..=100).contains(&limit)) {
        return Some(status_response(StatusCode::BAD_REQUEST));
    }
    // Only the already authorized, same-origin cover routes can serve bytes.
    // The metadata response contains no storage keys or signed URLs.
    let mut cover_src = None;
    if control.cover_upload_available {
        if view.registration_pending {
            let slots = PgCoverSlots::new(accounts.pool().clone());
            match tokio::time::timeout(
                std::time::Duration::from_secs(2),
                slots.registration_preview(&digest, book),
            )
            .await
            {
                Ok(Ok(Some(_))) => {
                    cover_src = Some(format!("/moderation/books/{book}/cover/card.webp"));
                }
                Ok(Ok(None)) => {}
                _ => return Some(status_response(StatusCode::SERVICE_UNAVAILABLE)),
            }
        }
        if cover_src.is_none() {
            cover_src = view.approved_cover_revision.map(|slot| {
                format!(
                    "/odmen/moderation/cover-preview/control/{book}/{}/{slot}",
                    view.visibility_status_revision
                )
            });
        }
    }
    match read().await {
        Ok(Ok(Some(current))) if current == view => {}
        Ok(Ok(_)) => return Some(status_response(StatusCode::NOT_FOUND)),
        _ => return Some(status_response(StatusCode::SERVICE_UNAVAILABLE)),
    }
    let content = render(book, &view, cover_src.as_deref());
    let html = pages::private_account_layout(&view.title, "Административный просмотр", &content);
    let html = crate::book_detail_shell::decorate(html, uri);
    let html = crate::cover_http::book_appearance_from_cookie(html, headers, true);
    let mut response = private_response(html, &[]);
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response.extensions_mut().insert(AdministrativePreview);
    Some(response)
}

fn remove_section(html: String, start: &str, end: &str) -> String {
    if let Some((before, rest)) = html.split_once(start)
        && let Some((_, after)) = rest.split_once(end)
    {
        return format!("{before}{after}");
    }
    html
}

fn notice(book: i64, view: &AdminBookPreview) -> String {
    let visibility = match view.visibility_status.as_str() {
        "active" => "Активна",
        "hidden" => "Скрыта",
        "blocked" => "Заблокирована",
        "pending_moderation" => "Ожидает модерации",
        _ => "Неизвестно",
    };
    let publication = match view.visibility.as_str() {
        "public" => "Опубликована автором",
        "draft" => "Черновик автора",
        _ => "Неизвестно",
    };
    let hold = if view.admin_hold {
        "<p>Действует административное удержание.</p>"
    } else {
        ""
    };
    let deletion = if view.lifecycle_status == "pending_deletion" {
        "<p>Книга ожидает удаления.</p>"
    } else {
        ""
    };
    format!(
        r#"<section id="book-state" class="book-section-card" aria-label="Состояние книги"><h2 class="book-section-card__title">Административный просмотр</h2><p>{publication} · {visibility}</p>{hold}{deletion}<p>Доступны метаданные книги. Права на чтение и управление не изменены.</p><nav class="book-owner-actions" aria-label="Модерация книги"><a class="ui-button ui-button--ghost ui-button--small" href="/moderation/books/control?q={book}">Контроль книг</a><a class="ui-button ui-button--ghost ui-button--small" href="/moderation/books/{book}/history">История решений</a></nav></section>"#
    )
}

/// Fill the same existing Book template, with no public/owner action slots.
/// Replace only original template markers, never reprocess user-supplied HTML.
fn render(book: i64, view: &AdminBookPreview, cover_src: Option<&str>) -> String {
    let title = escape_html(&view.title);
    let cover = cover_src.map_or_else(
        || r#"<div class="book-cover-xl"><span>Нет обложки</span></div>"#.to_owned(),
        |src| {
            format!(
                r#"<img class="book-cover-xl" src="{}" alt="Обложка книги «{title}»">"#,
                escape_html(src)
            )
        },
    );
    let age = match view.access_level.as_deref() {
        Some("adult") => r#"<span class="book-detail-v14__age">18+</span>"#,
        Some("pro_adult") => r#"<span class="book-detail-v14__age">21+</span>"#,
        _ => "",
    };
    let metadata = format!(
        "<p>{}</p><p>Автор: {} · Жанры: {}</p>",
        escape_html(&view.original_title),
        escape_html(&view.author_name),
        escape_html(&view.genres.join(", "))
    );
    let description = escape_html(&view.description).replace('\n', "<br>");
    let language = escape_html(&view.target_language);
    let notice = notice(book, view);
    let body = remove_section(
        include_str!("../../templates/book_detail.html").to_owned(),
        "<!--BOOK_READER_ACTIONS_START-->",
        "<!--BOOK_READER_ACTIONS_END-->",
    );
    let body = remove_section(
        body,
        "<!--BOOK_PUBLIC_SIDEBAR_START-->",
        "<!--BOOK_PUBLIC_SIDEBAR_END-->",
    );
    let mut html = String::new();
    let mut parts = body.split("<!--");
    html.push_str(parts.next().unwrap_or_default());
    for part in parts {
        if let Some((marker, tail)) = part.split_once("-->") {
            html.push_str(match marker {
                "BOOK_TITLE" => &title,
                "BOOK_COVER" => &cover,
                "BOOK_AGE_BADGE" => age,
                "BOOK_LANGUAGE" => &language,
                "BOOK_CREDITS" => &metadata,
                "BOOK_DESCRIPTION" => &description,
                "BOOK_STATE_NOTICE" => &notice,
                _ => "",
            });
            html.push_str(tail);
        }
    }
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_admin_mode_is_read_only_and_escapes_all_private_metadata() {
        let view = AdminBookPreview {
            title: "<script>title</script>".into(),
            original_title: "<original>".into(),
            description: "<!--BOOK_TITLE-->\n<script>body</script>".into(),
            author_name: "<author>".into(),
            target_language: "ru".into(),
            genres: vec!["<genre>".into()],
            access_level: Some("adult".into()),
            visibility: "draft".into(),
            visibility_status: "pending_moderation".into(),
            lifecycle_status: "active".into(),
            admin_hold: false,
            registration_pending: true,
            visibility_status_revision: 1,
            approved_cover_revision: None,
        };
        let html = render(42, &view, Some("/moderation/books/42/cover/card.webp"));
        assert!(html.contains("book-detail-v14"));
        assert!(html.contains("Административный просмотр"));
        assert!(html.contains("Ожидает модерации"));
        assert!(html.contains("&lt;script&gt;title&lt;/script&gt;"));
        assert!(html.contains("&lt;!--BOOK_TITLE--&gt;"));
        assert!(html.contains("&lt;script&gt;body&lt;/script&gt;"));
        assert!(html.contains("18+"));
        assert!(html.contains("/moderation/books/42/history"));
        assert!(html.contains("/moderation/books/42/cover/card.webp"));
        for forbidden in [
            "<script",
            "<form",
            "/me/books/",
            "book-hero-actions__follow",
            "book-detail-v14__right",
            "chapter-toc",
            "staging/covers/",
            "<!--",
        ] {
            assert!(!html.contains(forbidden), "{forbidden}");
        }
    }
}
