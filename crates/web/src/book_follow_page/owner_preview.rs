//! BOOK-UNIFY: use Book V14 at the canonical URL for a closed Book.
//! Only a verified owner may enter this projection. No public SEO,
//! recommendations, visits, purchase links, reader grants or S3 keys.
use super::{owner_toc, FollowBookControl};
use crate::{
    auth_cookies::private_response,
    book_detail_toc::BookReadState,
    pages::{self, escape_html},
    AppState, TocQuery,
};
use axum::{
    http::{HeaderMap, HeaderValue, StatusCode, Uri},
    response::Response,
};
use std::fmt::Write;
use tor_accounts::services::security::session_token_digest;
use tor_books::{
    repositories::{
        cover_slots::{PgCoverSlots, PublicCoverKind},
        postgres::{OwnerBookView, PgAuthoring},
    },
    services::authoring::{AuthorError, OwnedChapterCursor},
};
use tor_reading::{repositories::demand::PgContinuationDemand, services::toc::TocCursor};

fn error(error: AuthorError) -> Response {
    private_response(
        match error {
            AuthorError::Invalid => StatusCode::BAD_REQUEST,
            AuthorError::Missing | AuthorError::Forbidden => StatusCode::NOT_FOUND,
            AuthorError::Conflict => StatusCode::CONFLICT,
            AuthorError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        },
        &[],
    )
}

fn remove_section(html: String, start: &str, end: &str) -> String {
    if let Some((before, rest)) = html.split_once(start)
        && let Some((_, after)) = rest.split_once(end)
    {
        return format!("{before}{after}");
    }
    html
}

fn notice(book: i64, view: &OwnerBookView, retry: Option<i64>, csrf: &str) -> String {
    let (label, explanation) = if view.lifecycle == "ordinary_deleted" {
        ("Книга удалена", "Произведение недоступно читателям.")
    } else if view.lifecycle == "pending_deletion" {
        (
            "Книга ожидает удаления",
            "Заявка на удаление рассматривается модерацией.",
        )
    } else if view.held || view.visibility_status == "blocked" {
        (
            "Книга заблокирована",
            "На книгу действуют административные ограничения.",
        )
    } else if view.registration == "pending" {
        (
            "Ожидает модерации",
            "После одобрения книга станет доступна читателям.",
        )
    } else if view.registration == "rejected" {
        (
            "Регистрация отклонена",
            "Исправьте замечания и отправьте книгу повторно.",
        )
    } else if view.visibility_status == "hidden" {
        ("Книга скрыта", "Произведение недоступно читателям.")
    } else {
        ("Закрытый просмотр", "Страница доступна только владельцу.")
    };
    let mut html = format!(
        r#"<section id="book-state" class="book-section-card" aria-label="Состояние книги"><h2 class="book-section-card__title">{label}</h2><p>{explanation}</p>"#
    );
    if view.registration == "rejected"
        && let Some(reason) = view.rejection_reason.as_deref()
    {
        write!(
            html,
            "<p><strong>Причина отказа:</strong></p><p>{}</p>",
            escape_html(reason)
        )
        .expect("String");
    }
    if view.registration == "approved" {
        html.push_str("<p>Регистрация одобрена.</p>");
    }
    if view.visibility_status == "hidden" {
        html.push_str("<p>Текущая видимость книги: скрыта.</p>");
    }
    if view.held {
        html.push_str("<p>Действует административное удержание.</p>");
    }
    if view.registration == "rejected" {
        write!(
            html,
            r#"<p>Чтобы уточнить решение, <a href="/support">напишите в поддержку</a> и укажите номер книги {book}.</p>"#
        )
        .expect("String");
    }
    if let Some(revision) = retry {
        write!(
            html,
            r#"<form method="post" action="/me/books/{book}/registration-status"><input type="hidden" name="csrf_token" value="{}"><input type="hidden" name="expected_revision" value="{revision}"><button type="submit" class="ui-button">Отправить на модерацию повторно</button></form>"#,
            escape_html(csrf)
        )
        .expect("String");
    }
    if view.lifecycle == "pending_deletion" || view.lifecycle == "ordinary_deleted" {
        write!(
            html,
            r#"<a href="/me/books/{book}/settings/delete">Статус удаления</a>"#
        )
        .expect("String");
    }
    html.push_str("<!--BOOK_PENDING_PRICE--></section>");
    html
}

pub(crate) async fn private_book_response(
    state: &AppState,
    headers: &HeaderMap,
    id: u64,
    uri: &Uri,
    query: &TocQuery,
) -> Option<Response> {
    if query.view.as_deref() == Some("reader") {
        return None;
    }
    let control = state.follow_control.as_ref()?;
    let token = control.cookies.session_token(headers)?;
    let actor = match control.verified_reader(headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return None,
        Err(status) => return Some(private_response(status, &[])),
    };
    let book = i64::try_from(id).ok()?;
    let digest = session_token_digest(&token);
    let pool = control.accounts.pool().clone();
    let authoring = PgAuthoring::new(pool.clone());
    let view = match authoring.owner_book_view(actor, book, &digest).await {
        Ok(Some(view)) => view,
        Ok(None) => return None,
        Err(e) => return Some(error(e)),
    };
    // A public, active book can still be denied by the reader's age gate.
    // Ownership permits settings access, but must not reopen that denial.
    if view.visibility == "public" && view.visibility_status == "active" && view.can_manage() {
        return None;
    }
    let limit = query.limit.unwrap_or(100);
    let cursor = match query.after.as_deref() {
        None => None,
        Some(raw) => match TocCursor::parse_at_revision(raw) {
            Some((value, revision)) => Some((
                OwnedChapterCursor {
                    number: value.chapter_no,
                    id: value.chapter_id,
                },
                revision,
            )),
            None => return Some(private_response(StatusCode::BAD_REQUEST, &[])),
        },
    };
    if !(1..=100).contains(&limit) {
        return Some(private_response(StatusCode::BAD_REQUEST, &[]));
    }
    let can_manage = view.can_manage();
    let toc = if can_manage {
        let page = match authoring
            .private_owner_toc_page(actor, book, &digest, cursor, limit)
            .await
        {
            Ok(page) => page,
            Err(e) => return Some(error(e)),
        };
        owner_toc::render(
            id,
            page,
            limit,
            cursor.is_some(),
            control.paid_author_available,
            false,
            &BookReadState::default(),
        )
    } else {
        String::new()
    };
    let has_cover = if can_manage && control.cover_upload_available {
        match PgCoverSlots::new(pool)
            .owner_view(actor, book, PublicCoverKind::Main)
            .await
        {
            Ok(cover) => cover.is_some(),
            Err(_) => return Some(private_response(StatusCode::SERVICE_UNAVAILABLE, &[])),
        }
    } else {
        false
    };
    let retry = if can_manage && view.registration == "rejected" {
        match authoring
            .owner_registration_retry_revision(actor, book)
            .await
        {
            Ok(revision) => revision,
            Err(e) => return Some(error(e)),
        }
    } else {
        None
    };
    // Do not render a snapshot after an ownership, hold or visibility change.
    match authoring.owner_book_view(actor, book, &digest).await {
        Ok(Some(current)) if current == view => {}
        Ok(_) => return Some(private_response(StatusCode::NOT_FOUND, &[])),
        Err(e) => return Some(error(e)),
    }
    // Only the verified price scope is exposed while other owner tools are
    // frozen. A stale legacy pending flag is not sufficient.
    let pending_price = if view.lifecycle == "pending_deletion" {
        match authoring.owned_chapter_price_default(actor, book).await {
            Ok(price) => price.is_some(),
            Err(e) => return Some(error(e)),
        }
    } else {
        false
    };
    let (csrf, cookies) = control.cookies.csrf_for_page(headers);
    let mut content = render(
        book,
        &view,
        &toc,
        has_cover,
        control.cover_upload_available,
        retry,
        &csrf,
    );
    if pending_price {
        let link = format!(
            r#"<a class="ui-button ui-button--ghost ui-button--small" href="/me/books/{book}/settings?tab=access">Доступ и цены</a>"#
        );
        content = content.replace("<!--BOOK_PENDING_PRICE-->", &link);
    } else {
        content = content.replace("<!--BOOK_PENDING_PRICE-->", "");
    }
    let html = pages::private_account_layout(&view.title, "Закрытая страница книги", &content);
    let html = crate::book_detail_shell::decorate(html, uri);
    let html = crate::cover_http::book_appearance_from_cookie(html, headers, true);
    let mut response = private_response(html, &cookies);
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    Some(response)
}

fn render(
    book: i64,
    view: &OwnerBookView,
    toc: &str,
    has_cover: bool,
    uploads_enabled: bool,
    retry: Option<i64>,
    csrf: &str,
) -> String {
    let title = escape_html(&view.title);
    let preview = if has_cover {
        format!(
            r#"<img class="book-cover-xl" src="/me/books/{book}/cover/main.webp" alt="Обложка книги «{title}»">"#
        )
    } else {
        r#"<div class="book-cover-xl"><span>Нет обложки</span></div>"#.to_owned()
    };
    let cover = pages::book_card_parts::owner_cover_action(
        book,
        &view.title,
        has_cover,
        uploads_enabled && view.can_manage(),
        preview,
    );
    let (metadata, description, owner_actions, chapters) = if view.can_manage() {
        let metadata = format!(
            "<p>{}</p><p>Автор: {} · Язык: {} · Жанры: {}</p>",
            escape_html(&view.original_title),
            escape_html(&view.author_name),
            escape_html(&view.language),
            escape_html(&view.genres.join(", "))
        );
        let description = escape_html(&view.description).replace('\n', "<br>");
        let actions = format!(
            r#"<nav class="book-owner-actions" aria-label="Управление книгой"><a class="ui-button ui-button--ghost ui-button--small" href="/me/books/{book}/settings">Свойства книги</a><a class="ui-button ui-button--ghost ui-button--small" href="/books/{book}/stats">Статистика</a><a class="ui-button ui-button--ghost ui-button--small" href="/me/books/{book}/issues">Ошибки текста</a></nav>"#
        );
        let chapters = format!(
            r#"<section class="book-section-card chapter-toc" id="chapters" aria-labelledby="toc-title"><h2 class="book-section-card__title" id="toc-title">Главы</h2><nav class="book-chapter-actions" aria-label="Действия с главами"><a class="ui-button ui-button--small" href="/me/books/{book}/chapters/new">Добавить главу</a><a class="ui-button ui-button--ghost ui-button--small" href="/me/books/{book}/chapters/import">Импорт глав из файла</a></nav>{toc}</section>"#
        );
        (metadata, description, actions, chapters)
    } else {
        (String::new(), String::new(), String::new(), String::new())
    };
    let age = match view.access_level.as_str() {
        "adult" => r#"<span class="book-detail-v14__age">18+</span>"#,
        "pro_adult" => r#"<span class="book-detail-v14__age">21+</span>"#,
        _ => "",
    };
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
    body.replace("<!--BOOK_STATE_NOTICE-->", &notice(book, view, retry, csrf))
        .replace("<!--BOOK_TITLE-->", &title)
        .replace("<!--BOOK_COVER-->", &cover)
        .replace("<!--BOOK_AGE_BADGE-->", age)
        .replace("<!--BOOK_LANGUAGE-->", &escape_html(&view.language))
        .replace("<!--BOOK_CREDITS-->", &metadata)
        .replace("<!--BOOK_DESCRIPTION-->", &description)
        .replace("<!--BOOK_OWNER_ACTIONS-->", &owner_actions)
        .replace("<!--BOOK_OWNER_CHAPTER_ACTIONS-->", "")
        .replace("<!--BOOK_OWNER_EXTRA-->", "")
        .replace("<!--BOOK_OWNER_COVER_START-->", "")
        .replace("<!--BOOK_OWNER_COVER_END-->", "")
        .replace("<!--BATCH_PURCHASE_ACTION-->", "")
        .replace("<!--CHAPTERS-->", &chapters)
        .replace("<!--DELAYED_CHAPTERS-->", "")
        .replace("<!--BOOK_RELATED-->", "")
        .replace("<!--BOOK_CREATOR_RANDOM-->", "")
}

const COVER_START: &str = "<!--BOOK_OWNER_COVER_START-->";
const COVER_END: &str = "<!--BOOK_OWNER_COVER_END-->";
const EXTRA: &str = "<!--BOOK_OWNER_EXTRA-->";

pub(super) fn strip_owner_slots(html: String) -> String {
    html.replace(COVER_START, "")
        .replace(COVER_END, "")
        .replace(EXTRA, "")
}

/// Enrich only the verified owner's public page, never the reader mode.
/// The private candidate endpoint independently rechecks ownership on GET.
pub(super) async fn public_owner_extras(
    control: &FollowBookControl,
    headers: &HeaderMap,
    actor: i64,
    book: u64,
    mut html: String,
) -> Result<String, StatusCode> {
    let book = i64::try_from(book).map_err(|_| StatusCode::NOT_FOUND)?;
    let token = control
        .cookies
        .session_token(headers)
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let digest = session_token_digest(&token);
    let pool = control.accounts.pool().clone();
    let authoring = PgAuthoring::new(pool.clone());
    let view = authoring
        .owner_book_view(actor, book, &digest)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .filter(|v| v.can_manage() && v.visibility == "public" && v.visibility_status == "active")
        .ok_or(StatusCode::NOT_FOUND)?;
    if control.cover_upload_available
        && let Some((before, rest)) = html.split_once(COVER_START)
        && let Some((original, after)) = rest.split_once(COVER_END)
    {
        let private_cover = PgCoverSlots::new(pool.clone())
            .owner_view(actor, book, PublicCoverKind::Main)
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
            .is_some();
        let preview = if private_cover {
            format!(
                r#"<img class="book-cover-xl" src="/me/books/{book}/cover/main.webp" alt="Обложка книги «{}»">"#,
                escape_html(&view.title)
            )
        } else {
            original.to_owned()
        };
        let cover = pages::book_card_parts::owner_cover_action(
            book,
            &view.title,
            private_cover || original.contains("<img "),
            true,
            preview,
        );
        html = format!("{before}{cover}{after}");
    }
    let count = PgContinuationDemand::new(pool)
        .current_count(book)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if authoring
        .owner_book_view(actor, book, &digest)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .as_ref()
        != Some(&view)
    {
        return Err(StatusCode::NOT_FOUND);
    }
    let extra = format!(
        r#"<p class="owner-toc-mode"><a href="/me/stats/continuations">Читатели ждут продолжения: {count}</a></p>"#
    );
    Ok(strip_owner_slots(html.replace(EXTRA, &extra)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rejected_book() -> OwnerBookView {
        OwnerBookView {
            title: "<unsafe title>".to_owned(),
            description: "<script>description</script>".to_owned(),
            author_name: "Author".to_owned(),
            original_title: "Original".to_owned(),
            language: "ru".to_owned(),
            genres: vec!["Fantasy".to_owned()],
            access_level: "basic".to_owned(),
            registration: "rejected".to_owned(),
            rejection_reason: Some("<script>reason</script>".to_owned()),
            visibility: "draft".to_owned(),
            visibility_status: "hidden".to_owned(),
            lifecycle: "active".to_owned(),
            held: false,
            order_revision: 1,
        }
    }

    #[test]
    fn canonical_rejection_keeps_csrf_and_revision_without_reader_actions() {
        let view = rejected_book();
        let html = render(42, &view, "", true, true, Some(7), "<csrf>");
        assert!(html.contains("id=\"book-state\""));
        assert!(html.contains("Регистрация отклонена"));
        assert!(html.contains("&lt;script&gt;reason&lt;/script&gt;"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("&lt;unsafe title&gt;"));
        assert!(html.contains("action=\"/me/books/42/registration-status\""));
        assert!(html.contains("name=\"csrf_token\" value=\"&lt;csrf&gt;\""));
        assert!(html.contains("name=\"expected_revision\" value=\"7\""));
        assert!(html.contains("/me/books/42/cover/main.webp"));
        assert!(html.contains("/me/books/42/settings#bp-cover"));
        assert!(html.contains("/me/books/42/chapters/new"));
        assert!(!html.contains("/me/books/42/publish"));
        assert!(!html.contains("book-hero-actions__follow"));
        assert!(!html.contains("<!--PRIMARY_ACTION-->"));
        assert!(!html.contains("<!--BOOK_DETAIL_RECOMMENDATIONS-->"));
        assert!(!html.contains("<!--DELAYED_CHAPTERS-->"));
    }

    #[test]
    fn blocked_canonical_page_has_status_but_no_author_mutations() {
        let mut view = rejected_book();
        view.visibility_status = "blocked".to_owned();
        view.held = true;
        let html = render(42, &view, "", false, true, None, "<csrf>");
        assert!(html.contains("Книга заблокирована"));
        assert!(!html.contains("description&lt;/script&gt;"));
        assert!(!html.contains("name=\"csrf_token\""));
        assert!(!html.contains("/me/books/42/chapters/"));
        assert!(!html.contains("/me/books/42/settings#bp-cover"));
        assert!(!html.contains("book-owner-actions"));
        assert!(!html.contains("<!--PRIMARY_ACTION-->"));
    }
}
