//! Book-scoped S009 index views, under the existing reviewed /collections route.
use super::{
    denied, escape_html, failed, generate_session_token, page, CollectionState, HeaderMap,
    Response, StatusCode,
};
use serde::Deserialize;
use std::fmt::Write as _;

#[derive(Default, Deserialize)]
pub(super) struct IndexQuery {
    pub(super) book_id: Option<i64>,
    mode: Option<String>,
    before: Option<i64>,
}

pub(super) async fn filtered(
    state: &CollectionState,
    headers: &HeaderMap,
    viewer: Option<i64>,
    book: i64,
    query: IndexQuery,
) -> Response {
    if query.before.is_some_and(|id| id <= 0) {
        return denied(StatusCode::BAD_REQUEST);
    }
    let title = match state.collections.visible_book_title(book, viewer).await {
        Ok(Some(title)) => escape_html(&title),
        Ok(None) => return denied(StatusCode::NOT_FOUND),
        Err(error) => return failed(error),
    };
    let mut html = format!(
        r#"<section class="section tor-public-surface tor-collection-index"><div class="container"><nav class="tor-public-breadcrumbs"><a href="/books/{book}">Вернуться к книге</a></nav>"#
    );
    match query.mode.as_deref() {
        None => {
            let rows = match state
                .collections
                .public_containing_book(book, query.before, viewer)
                .await
            {
                Ok(rows) => rows,
                Err(error) => return failed(error),
            };
            write!(html, r#"<header class="ui-page-header"><h1 class="ui-page-header__title">В коллекциях: {title}</h1></header><div class="tor-collection-list">"#).expect("String");
            for row in rows.iter().take(50) {
                write!(
                    html,
                    r#"<article class="tor-collection-tile"><h3><a href="/collections/{}">{}</a></h3></article>"#,
                    row.id,
                    escape_html(&row.title)
                )
                .expect("String");
            }
            html.push_str("</div>");
            if rows.is_empty() {
                html.push_str("<p>Публичных коллекций пока нет.</p>");
            }
            if rows.len() > 50 {
                write!(
                    html,
                    r#"<p><a href="/collections?book_id={book}&amp;before={}">Следующие коллекции</a></p>"#,
                    rows[49].id
                )
                .expect("String");
            }
            write!(
                html,
                r#"<a class="ui-button ui-button--ghost" href="/collections?book_id={book}&amp;mode=add">Добавить в свою коллекцию</a></div></section>"#
            )
            .expect("String");
            page("В коллекциях", &html, &[])
        }
        Some("add") => {
            write!(html, r#"<header class="ui-page-header"><h1 class="ui-page-header__title">Добавить в коллекцию: {title}</h1></header>"#).expect("String");
            let Some(actor) = viewer else {
                write!(
                    html,
                    r#"<p><a href="/login?next=/books/{book}">Войдите, чтобы добавить книгу в коллекцию</a></p></div></section>"#
                )
                .expect("String");
                return page("Добавить в коллекцию", &html, &[]);
            };
            let rows = match state
                .collections
                .own_addable_collections(actor, book, query.before)
                .await
            {
                Ok(rows) => rows,
                Err(error) => return failed(error),
            };
            let (csrf, cookies) = state.cookies.csrf_for_page(headers);
            let raw_csrf = csrf;
            let csrf = escape_html(&raw_csrf);
            if rows.is_empty() {
                html.push_str("<p>Нет коллекций, в которые можно добавить эту книгу.</p>");
            }
            html.push_str(r#"<div class="tor-collection-list">"#);
            for row in rows.iter().take(50) {
                write!(
                    html,
                    r#"<form class="tor-collection-tile" method="post" action="/collections/{}/books"><input type="hidden" name="book_id" value="{book}"><input type="hidden" name="expected_revision" value="{}"><input type="hidden" name="csrf_token" value="{csrf}"><button type="submit" class="ui-button ui-button--ghost">Добавить в «{}»</button></form>"#,
                    row.id,
                    row.revision,
                    escape_html(&row.title)
                )
                .expect("String");
            }
            html.push_str("</div>");
            if rows.len() > 50 {
                write!(
                    html,
                    r#"<p><a href="/collections?book_id={book}&amp;mode=add&amp;before={}">Следующие коллекции</a></p>"#,
                    rows[49].id
                )
                .expect("String");
            }
            write!(
                html,
                r#"<h2>Новая коллекция</h2><form method="post" action="/collections"><input type="hidden" name="book_id" value="{book}"><label>Название<input class="ui-input" name="title" maxlength="160" required></label><label>Видимость<select class="ui-select" name="visibility"><option value="private">Личная</option><option value="public">Публичная</option></select></label><input type="hidden" name="request_key" value="{}"><input type="hidden" name="csrf_token" value="{csrf}"><button class="ui-button ui-button--primary" type="submit">Создать и добавить книгу</button></form></div></section>"#,
                escape_html(&generate_session_token())
            )
            .expect("String");
            let prefix = r#"<section class="section tor-public-surface tor-collection-index"><div class="container">"#;
            let content = html
                .strip_prefix(prefix)
                .and_then(|body| body.strip_suffix("</div></section>"))
                .expect("collection add page wrapper");
            let body = crate::pages::account_workspace(
                "/collections",
                &raw_csrf,
                "tor-public-surface tor-collection-index",
                content,
            );
            page("Добавить в коллекцию", &body, &cookies)
        }
        Some(_) => denied(StatusCode::BAD_REQUEST),
    }
}

// Keep the existing bounded collection catalogue and its visibility authority.
pub(super) async fn general(s: &CollectionState, h: &HeaderMap, viewer: Option<i64>) -> Response {
    let collections = match s.collections.list(viewer).await {
        Ok(v) => v,
        Err(e) => return failed(e),
    };
    let (csrf, cookies) = s.cookies.csrf_for_page(h);
    let mut html = String::from(
        r#"<header class="ui-page-header"><div class="ui-page-header__content">
        <h1 class="ui-page-header__title">Подборки книг</h1></div></header>"#,
    );
    if collections.is_empty() {
        html.push_str(r#"<section class="book-section-card collection-empty"><h2>Подборок пока нет.</h2><p>Создайте подборку, чтобы собирать книги по темам.</p></section>"#);
    }
    html.push_str(r#"<div class="tor-collection-list">"#);
    for c in &collections {
        let visibility = if c.visibility == "private" {
            "Личная"
        } else {
            "Публичная"
        };
        write!(
            html,
            r#"<article class="tor-collection-tile"><span class="tor-public-kicker">{visibility}</span>
            <h2><a href="/collections/{}">{}</a></h2><p>{}</p></article>"#,
            c.id,
            escape_html(&c.title),
            escape_html(&c.description)
        )
        .expect("HTML");
    }
    html.push_str("</div>");
    if viewer.is_some() {
        write!(
            html,
            r#"<section class="tor-public-panel collection-create"><h2>Новая подборка</h2>
            <p class="ui-page-header__text">Подборка не открывает доступ к платным главам.</p>
            <form class="auth-form" action="/collections" method="post">
            <label>Название<input class="ui-input" name="title" required maxlength="160"></label>
            <label>Видимость<select class="ui-select" name="visibility">
            <option value="private">Личная</option><option value="public">Публичная</option></select></label>
            <input type="hidden" name="request_key" value="{}">
            <input type="hidden" name="csrf_token" value="{}">
            <button class="ui-button ui-button--primary" type="submit">Создать</button></form></section>"#,
            generate_session_token(),
            escape_html(&csrf)
        )
        .expect("HTML");
    } else {
        html.push_str(
            r#"<p><a class="ui-button ui-button--ghost" href="/login">Войти для создания</a></p>"#,
        );
    }
    let content = if viewer.is_some() {
        crate::pages::account_workspace(
            "/collections",
            &csrf,
            "tor-public-surface tor-collection-index",
            &html,
        )
    } else {
        format!(
            r#"<section class="section tor-public-surface tor-collection-index"><div class="container">{html}</div></section>"#
        )
    };
    if viewer.is_none() {
        return super::collection_response(
            crate::pages::layout_with_seo(
                "Подборки книг",
                "Публичные тематические подборки произведений.",
                &content,
                &crate::pages::seo_head::collections_index_head(),
            ),
            &cookies,
        );
    }
    page("Подборки книг", &content, &cookies)
}
