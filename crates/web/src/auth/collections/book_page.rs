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
    q: Option<String>,
    scope: Option<String>,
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

// COLLECTIONS-V1: native filters, compact creation and real preview cards.
pub(super) async fn general(
    s: &CollectionState,
    h: &HeaderMap,
    viewer: Option<i64>,
    query: IndexQuery,
) -> Response {
    let scope = query.scope.as_deref().unwrap_or("all");
    let search = query.q.as_deref().unwrap_or("").trim();
    if !matches!(scope, "all" | "mine")
        || (scope == "mine" && viewer.is_none())
        || search.chars().count() > 160
        || search.contains('\0')
        || query.before.is_some_and(|id| id <= 0)
    {
        return denied(StatusCode::BAD_REQUEST);
    }
    let collections = match s
        .collections
        .list_for_index(viewer, scope == "mine", search, query.before)
        .await
    {
        Ok(v) => v,
        Err(e) => return failed(e),
    };
    let (csrf, cookies) = s.cookies.csrf_for_page(h);
    let search_html = escape_html(search);
    let mut html = String::from(
        r#"<header class="ui-page-header"><div class="ui-page-header__content"><h1 class="ui-page-header__title">Подборки книг</h1></div></header>"#,
    );
    write!(
        html,
        r#"<form class="tor-collection-toolbar" action="/collections" method="get"><label class="tor-collection-search">Поиск по названию<input class="ui-input" type="search" name="q" value="{search_html}" maxlength="160" placeholder="Название подборки"></label><button class="ui-button ui-button--primary" name="scope" value="{scope}" type="submit">Найти</button><div class="tor-collection-scopes" role="group" aria-label="Раздел подборок">"#
    )
    .expect("String");
    for (value, label) in [("all", "Все подборки"), ("mine", "Мои подборки")]
    {
        if value == "mine" && viewer.is_none() {
            continue;
        }
        let current = if value == scope {
            r#" aria-pressed="true""#
        } else {
            r#" aria-pressed="false""#
        };
        write!(
            html,
            r#"<button class="ui-button ui-button--ghost" name="scope" value="{value}" type="submit"{current}>{label}</button>"#
        )
        .expect("String");
    }
    html.push_str("</div></form>");
    if viewer.is_some() {
        let open = if collections.is_empty() && search.is_empty() && query.before.is_none() {
            " open"
        } else {
            ""
        };
        write!(
            html,
            r#"<details class="tor-public-panel collection-create"{open}><summary>+ Новая подборка</summary><form class="auth-form tor-collection-create-form" action="/collections" method="post"><label>Название<input class="ui-input" name="title" required maxlength="160"></label><label>Видимость<select class="ui-select" name="visibility"><option value="private">Личная</option><option value="public">Публичная</option></select></label><input type="hidden" name="request_key" value="{}"><input type="hidden" name="csrf_token" value="{}"><button class="ui-button ui-button--primary" type="submit">Создать</button><p class="tor-public-kicker">Подборка не открывает доступ к платным главам.</p></form></details>"#,
            escape_html(&generate_session_token()),
            escape_html(&csrf)
        )
        .expect("HTML");
    } else {
        html.push_str(
            r#"<p><a class="ui-button ui-button--ghost" href="/login">Войти для создания</a></p>"#,
        );
    }
    if collections.is_empty() {
        let message = if search.is_empty() && query.before.is_none() {
            "Подборок пока нет."
        } else {
            "Подборки не найдены."
        };
        write!(
            html,
            r#"<p class="ui-empty-state tor-collection-index-empty">{message}</p>"#
        )
        .expect("String");
    } else {
        html.push_str(r#"<div class="tor-collection-list tor-collection-cards">"#);
        for card in collections.iter().take(50) {
            let c = &card.collection;
            let visibility = if c.visibility == "private" {
                "Личная"
            } else {
                "Публичная"
            };
            let own = if viewer == Some(c.owner_user_id) {
                " · Моя"
            } else {
                ""
            };
            write!(
                html,
                r#"<article class="tor-collection-tile tor-collection-card" data-collection-id="{}"><a class="tor-collection-card__art" href="/collections/{}" aria-label="Открыть подборку {}">"#,
                c.id,
                c.id,
                escape_html(&c.title)
            )
            .expect("String");
            if card.cover_book_ids.is_empty() {
                html.push_str(
                    r#"<span class="tor-collection-card__placeholder" aria-hidden="true">▤</span>"#,
                );
            } else {
                for id in &card.cover_book_ids {
                    html.push_str(r#"<div class="tor-collection-card__cover" aria-hidden="true">"#);
                    html.push_str(&crate::pages::book_card_parts::mini_cover(*id, true));
                    html.push_str("</div>");
                }
            }
            write!(
                html,
                r#"</a><div class="tor-collection-card__body"><p class="tor-public-kicker">{visibility}{own} · Книг: {}</p><h2><a href="/collections/{}">{}</a></h2>"#,
                card.visible_books,
                c.id,
                escape_html(&c.title)
            )
            .expect("String");
            if !c.description.is_empty() {
                write!(html, "<p>{}</p>", escape_html(&c.description)).expect("String");
            }
            html.push_str("</div></article>");
        }
        html.push_str("</div>");
        if collections.len() > 50 {
            write!(
                html,
                r#"<form class="tor-collection-pagination" action="/collections" method="get"><input type="hidden" name="q" value="{search_html}"><input type="hidden" name="scope" value="{scope}"><input type="hidden" name="before" value="{}"><button class="ui-button ui-button--ghost" type="submit">Следующие подборки</button></form>"#,
                collections[49].collection.id
            )
            .expect("String");
        }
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
