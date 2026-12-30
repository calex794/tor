//! S020: directed promotional related-book management.
//! Search uses a full main title or exact ID; no private candidate information.
use super::{book_origin_metadata::properties_tabs, deny, session_user, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{Form, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Html, Redirect, Response},
    routing::{get, post},
    Router,
};
use serde::Deserialize;
use std::{collections::HashSet, fmt::Write as _};
use tor_books::{
    repositories::postgres::{ManagedRelatedBooks, RelatedBookCard},
    services::authoring::AuthorError,
};
use tor_recommendations::repositories::{
    feedback::{BookPageShelves, BookShelfCard},
    PgRecommendations,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SearchForm {
    title: String,
    csrf_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LinkForm {
    target_id: i64,
    csrf_token: Option<String>,
}

pub(super) fn router() -> Router<AuthState> {
    Router::new()
        .route("/me/books/{id}/settings/related", get(page))
        .route("/me/books/{id}/settings/related/search", post(search))
        .route("/me/books/{id}/settings/related/add", post(add))
        .route("/me/books/{id}/settings/related/remove", post(remove))
}

fn error_response(error: AuthorError) -> Response {
    match error {
        AuthorError::Missing | AuthorError::Forbidden => deny(StatusCode::NOT_FOUND),
        AuthorError::Invalid => deny(StatusCode::BAD_REQUEST),
        AuthorError::Conflict => deny(StatusCode::CONFLICT),
        AuthorError::Unavailable => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn automatic_shelves(state: &AuthState, actor: i64, id: i64) -> Option<BookPageShelves> {
    if !crate::product_defaults::enabled("TOR_RECOMMENDATIONS_ENABLED") {
        return None;
    }
    PgRecommendations::new(state.accounts.pool().clone())
        .book_page_shelves(Some(actor), id)
        .await
        .ok()
}

fn automatic_list(cards: &[BookShelfCard], seen: &mut HashSet<i64>) -> String {
    let mut list = String::new();
    for card in cards {
        if card.id <= 0 || !seen.insert(card.id) {
            continue;
        }
        write!(
            list,
            r#"<li><a href="/books/{}">{}</a></li>"#,
            card.id,
            pages::escape_html(&card.title),
        )
        .expect("String");
    }
    if list.is_empty() {
        "<p>Нет доступных книг.</p>".to_owned()
    } else {
        format!(r#"<ul class="bp-promo-list">{list}</ul>"#)
    }
}

fn render(
    id: i64,
    book: &ManagedRelatedBooks,
    csrf: &str,
    candidates: &[RelatedBookCard],
    info: &str,
    shelves: Option<&BookPageShelves>,
) -> Html<String> {
    let mut current = String::new();
    for link in &book.linked {
        write!(
            current,
            r#"<li><a href="/books/{target}">{title}</a>
              <form method="post" action="/me/books/{id}/settings/related/remove" class="author-editor__actions">
              <input type="hidden" name="csrf_token" value="{csrf}">
              <input type="hidden" name="target_id" value="{target}">
              <button type="submit" class="ui-button ui-button--ghost">Удалить связь</button></form></li>"#,
            target = link.id,
            title = pages::escape_html(&link.title),
            csrf = pages::escape_html(csrf),
        )
        .expect("String");
    }
    if current.is_empty() {
        current.push_str("<li>Связанных публичных книг пока нет.</li>");
    }
    let mut options = String::new();
    for link in candidates {
        if book.linked.iter().any(|entry| entry.id == link.id) {
            continue;
        }
        write!(
            options,
            r#"<option value="{target}">{title} · №{target}</option>"#,
            title = pages::escape_html(&link.title),
            target = link.id,
        )
        .expect("String");
    }
    let options = if options.is_empty() {
        String::new()
    } else {
        format!(
            r#"<form class="auth-form" method="post" action="/me/books/{id}/settings/related/add">
            <input type="hidden" name="csrf_token" value="{csrf}">
            <label for="related-target">Выберите найденную книгу</label>
            <select class="ui-input" id="related-target" name="target_id" required>
            <option value="">Выберите книгу</option>{options}</select>
            <button type="submit" class="ui-button">Добавить книгу</button></form>"#,
            csrf = pages::escape_html(csrf),
        )
    };
    let mut seen: HashSet<i64> = book.linked.iter().map(|card| card.id).collect();
    seen.insert(id);
    let (team, author) = match shelves {
        Some(shelves) => (
            automatic_list(&shelves.team, &mut seen),
            automatic_list(&shelves.creator_top, &mut seen),
        ),
        None => (
            "<p>Автоматическая подборка сейчас недоступна.</p>".to_owned(),
            "<p>Автоматическая подборка сейчас недоступна.</p>".to_owned(),
        ),
    };
    let tabs = properties_tabs(id, true);
    let content = format!(
        r#"<header class="ui-page-header ui-page-header--stackable book-settings-header">
         <div class="ui-page-header__content"><h1 class="ui-page-header__title">Свойства книги</h1>
         <p class="ui-page-header__text">{title} · №{id}</p></div>
         <div class="ui-page-header__actions"><a class="ui-button ui-button--ghost" href="/me/books/{id}">К книге</a></div></header>
         <div class="bp-layout" data-bp-default="promo">{tabs}<div class="bp-sections">
         <section id="bp-promo" class="book-section-card"><h2>Связанные книги</h2>
         <p>Связи односторонние: выбранные книги рекомендуются только на странице этой книги. Добавлять можно только существующие публичные книги.
         Скрытые и заблокированные книги никогда не появляются среди кандидатов.</p>
         <ul class="bp-promo-list">{current}</ul>
         <form method="post" class="auth-form"
               action="/me/books/{id}/settings/related/search">
         <input type="hidden" name="csrf_token" value="{csrf}">
         <label for="related-name">Полное название или ID публичной книги</label>
         <input id="related-name" name="title" maxlength="200" required class="ui-input">
         <button type="submit" class="ui-button">Найти</button>
         </form><p>{info}</p>{options}
         <h2>Книги команды</h2>{team}
         <h2>Другие книги переводчика</h2>{author}
         <p>Автоматические подборки зависят от доступности книг для конкретного читателя.</p>
         </section></div></div>"#,
        title = pages::escape_html(&book.title),
        csrf = pages::escape_html(csrf),
        info = pages::escape_html(info),
    );
    pages::private_account_layout(
        "Свойства книги",
        "Промо",
        &pages::account_workspace(
            &format!("/me/books/{id}/settings/related"),
            csrf,
            "author-workspace author-editor bp book-property-editor",
            &content,
        ),
    )
}

pub(super) async fn page(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    };
    let book = match state.authoring.manageable_related_books(actor, id).await {
        Ok(Some(book)) => book,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(error) => return error_response(error),
    };
    let (csrf, set_cookies) = state.cookies.csrf_for_page(&headers);
    let shelves = automatic_shelves(&state, actor, id).await;
    private_response(
        render(id, &book, &csrf, &[], "", shelves.as_ref()),
        &set_cookies,
    )
}

pub(super) async fn search(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<SearchForm>,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || !state
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    let book = match state.authoring.manageable_related_books(actor, id).await {
        Ok(Some(book)) => book,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(error) => return error_response(error),
    };
    let matches = match state
        .authoring
        .find_related_candidates(actor, id, &form.title)
        .await
    {
        Ok(rows) => rows,
        Err(error) => return error_response(error),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    let info = if matches.is_empty() {
        "Публичная книга с таким названием или ID не найдена."
    } else if matches
        .iter()
        .all(|candidate| book.linked.iter().any(|entry| entry.id == candidate.id))
    {
        "Найденные книги уже добавлены."
    } else {
        "Выберите книгу из результатов поиска."
    };
    let shelves = automatic_shelves(&state, actor, id).await;
    private_response(
        render(id, &book, &csrf, &matches, info, shelves.as_ref()),
        &cookies,
    )
}

pub(super) async fn add(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<LinkForm>,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || !state
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    if let Err(error) = state
        .authoring
        .add_related_book(actor, id, form.target_id)
        .await
    {
        return error_response(error);
    }
    private_response(
        Redirect::to(&format!("/me/books/{id}/settings/related")),
        &[],
    )
}

pub(super) async fn remove(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<LinkForm>,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || !state
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    if let Err(error) = state
        .authoring
        .remove_related_book(actor, id, form.target_id)
        .await
    {
        return error_response(error);
    }
    private_response(
        Redirect::to(&format!("/me/books/{id}/settings/related")),
        &[],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn s020_related_book_page_never_interpolates_private_html() {
        let example = ManagedRelatedBooks {
            title: "<script>unsafe</script>".to_owned(),
            linked: vec![RelatedBookCard {
                id: 52,
                title: "<img src=x onerror=alert(1)>".to_owned(),
            }],
        };
        let shelves = BookPageShelves {
            creator_top: vec![BookShelfCard {
                id: 61,
                title: "Другая & книга".to_owned(),
            }],
            team: vec![BookShelfCard {
                id: 52,
                title: "Не повторять связь".to_owned(),
            }],
            ..BookPageShelves::default()
        };
        let html = render(17, &example, "secret", &[], "", Some(&shelves)).0;
        assert!(html.contains("data-bp-default=\"promo\""));
        assert_eq!(html.matches("data-bp-tab=").count(), 6);
        assert!(html.contains("Другие книги переводчика"));
        assert!(html.contains("Книги команды"));
        assert!(html.contains("Другая &amp; книга"));
        assert!(!html.contains("Не повторять связь"));
        assert!(html.contains("&lt;script&gt;unsafe&lt;/script&gt;"));
        assert!(html.contains("&lt;img"));
        assert!(!html.contains("<img src=x"));
        assert!(html.contains("related/remove"));
        let candidate = RelatedBookCard {
            id: 53,
            title: "<unsafe>".into(),
        };
        let result = render(17, &example, "secret", &[candidate], "", None).0;
        assert!(result.contains(r#"name="target_id" required"#));
        assert!(result.contains(r#"<option value="53">&lt;unsafe&gt; · №53</option>"#));
        assert!(!result.contains("<unsafe>"));
    }
}
