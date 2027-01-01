//! S020: directed promotional related-book management.
//! Search uses a full main title or exact ID; no private candidate information.
mod creator;

use super::{
    book_origin_metadata::{properties_header, properties_tabs},
    deny, session_user, AuthState,
};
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
    scope: Option<String>,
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
        .route(
            "/me/books/{id}/settings/related",
            get(page).post(creator::save),
        )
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
    search: Option<&SearchForm>,
    automatic: (Option<&BookPageShelves>, &str),
) -> Html<String> {
    let mut current = String::new();
    for link in &book.linked {
        write!(
            current,
            r#"<li class="bp-promo-row"><div><a href="/books/{target}">{title}</a><small>№{target}</small></div>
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
            r#"<li class="bp-promo-row"><div><a href="/books/{target}">{title}</a><small>№{target}</small></div>
              <form method="post" action="/me/books/{id}/settings/related/add" class="author-editor__actions">
              <input type="hidden" name="csrf_token" value="{csrf}">
              <input type="hidden" name="target_id" value="{target}">
              <button type="submit" class="ui-button">Добавить книгу</button></form></li>"#,
            title = pages::escape_html(&link.title),
            target = link.id,
            csrf = pages::escape_html(csrf),
        )
        .expect("String");
    }
    let options = if options.is_empty() {
        String::new()
    } else {
        format!(r#"<ul class="bp-promo-list">{options}</ul>"#)
    };
    let mut seen: HashSet<i64> = book.linked.iter().map(|card| card.id).collect();
    seen.insert(id);
    // Keep deduplication against the public team shelf, without exposing a
    // separate team-shelf editor in properties.
    let (shelves, editor) = automatic;
    let author = match shelves {
        Some(shelves) => {
            let _ = automatic_list(&shelves.team, &mut seen);
            automatic_list(&shelves.creator_top, &mut seen)
        }
        None => "<p>Автоматическая подборка сейчас недоступна.</p>".to_owned(),
    };
    let scope = search
        .and_then(|form| form.scope.as_deref())
        .unwrap_or("all");
    let query = pages::escape_html(search.map_or("", |form| form.title.as_str()));
    let mut filters = String::new();
    for (key, label) in [
        ("all", "Все книги"),
        ("mine", "Мои книги"),
        ("team", "Книги команды"),
    ] {
        let checked = if scope == key { " checked" } else { "" };
        write!(
            filters,
            r#"<label><input type="radio" name="scope" value="{key}"{checked}>{label}</label>"#
        )
        .expect("String");
    }
    let tabs = properties_tabs(id, true);
    let content = format!(
        r#"{header}
         <div class="bp-layout" data-bp-default="promo">{tabs}<div class="bp-sections">
         <section id="bp-promo" class="book-section-card"><h2>Связанные книги</h2>
         <p>Связи односторонние: выбранные книги рекомендуются только на странице этой книги. Добавлять можно только существующие публичные книги.
         Скрытые и заблокированные книги никогда не появляются среди кандидатов.</p>
         <ul class="bp-promo-list">{current}</ul>
         <form method="post" class="auth-form bp-promo-search"
               action="/me/books/{id}/settings/related/search">
         <input type="hidden" name="csrf_token" value="{csrf}">
         <label class="bp-float-field"><input id="related-name" name="title" value="{query}" maxlength="200" required class="ui-input" placeholder=" "><span>Название, ID или ссылка на книгу</span></label>
         <button type="submit" class="ui-button">Найти</button>
         <fieldset class="bp-promo-filters" aria-label="Область поиска">{filters}</fieldset>
         </form><div aria-live="polite"><p>{info}</p>{options}</div>
         <div class="bp-owner-group"><h2>Автоматические подборки</h2>
         {editor}<div class="bp-preview-heading"><h3>Предпросмотр рекомендаций</h3>
         <a href="/me/books/{id}/settings/related">Обновить выборку</a></div>
         <div aria-label="Другие книги переводчика">{author}</div>
         <p>Автоматические подборки зависят от доступности книг для конкретного читателя.</p></div>
         </section></div></div>"#,
        header = properties_header(id, &book.title),
        csrf = pages::escape_html(csrf),
        info = pages::escape_html(info),
    );
    pages::private_account_layout(
        "Свойства книги",
        "Промо",
        &pages::account_workspace(
            &format!("/me/books/{id}/settings/related"),
            csrf,
            "author-workspace author-editor bp author-covers-page book-property-editor",
            &content,
        ),
    )
}

// Only successful owner pages with the real creator editor need the
// existing local UI script. Other members, redirects and errors keep the
// default script-free private policy. No blob or external script permission.
fn promo_response(html: Html<String>, cookies: &[String], creator_editor: bool) -> Response {
    let response = private_response(html, cookies);
    if creator_editor {
        super::book_description::with_description_counter(response, false)
    } else {
        response
    }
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
    let editor = match state.authoring.creator_promo(actor, id).await {
        Ok(Some(data)) => creator::fields(id, &data, &csrf),
        Ok(None) => String::new(),
        Err(error) => return error_response(error),
    };
    let shelves = automatic_shelves(&state, actor, id).await;
    promo_response(
        render(id, &book, &csrf, &[], "", None, (shelves.as_ref(), &editor)),
        &set_cookies,
        !editor.is_empty(),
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
    let scope = form.scope.as_deref().unwrap_or("all");
    let matches = match state
        .authoring
        .find_related_candidates_scoped(actor, id, &form.title, scope)
        .await
    {
        Ok(rows) => rows,
        Err(error) => return error_response(error),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    let info = if matches.is_empty() {
        "В выбранной области книга не найдена."
    } else if matches
        .iter()
        .all(|candidate| book.linked.iter().any(|entry| entry.id == candidate.id))
    {
        "Найденные книги уже добавлены."
    } else {
        "Выберите книгу из результатов поиска."
    };
    let editor = match state.authoring.creator_promo(actor, id).await {
        Ok(Some(data)) => creator::fields(id, &data, &csrf),
        Ok(None) => String::new(),
        Err(error) => return error_response(error),
    };
    let shelves = automatic_shelves(&state, actor, id).await;
    promo_response(
        render(
            id,
            &book,
            &csrf,
            &matches,
            info,
            Some(&form),
            (shelves.as_ref(), &editor),
        ),
        &cookies,
        !editor.is_empty(),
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
    fn s020_promo_script_permission_is_owner_editor_only() {
        for editor in [false, true] {
            let response = promo_response(Html(String::new()), &[], editor);
            let headers = response.headers();
            let csp = headers["content-security-policy"].to_str().unwrap();
            assert_eq!(headers["cache-control"], "no-store");
            assert!(csp.contains(if editor {
                "script-src 'self';"
            } else {
                "script-src 'none';"
            }));
            assert!(csp.contains("frame-ancestors 'none'"));
            assert!(csp.contains("form-action 'self'"));
            assert!(csp.contains("default-src 'none'"));
            assert!(!csp.contains("unsafe-inline"));
            assert!(!csp.contains("unsafe-eval"));
            assert!(!csp.contains("blob:"));
            assert!(!csp.contains("connect-src"));
        }
    }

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
        let preview = (Some(&shelves), "");
        let html = render(17, &example, "secret", &[], "", None, preview).0;
        assert!(html.contains("data-bp-default=\"promo\""));
        assert!(html.contains(
            r#"<a class="bp-book-title" href="/books/17">&lt;script&gt;unsafe&lt;/script&gt;</a>"#
        ));
        assert_eq!(html.matches("data-bp-tab=").count(), 6);
        assert!(html.contains("Другие книги переводчика"));
        assert!(!html.contains("<h2>Книги команды</h2>"));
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
        assert!(html.contains(r#"name="scope" value="all" checked"#));
        let form = SearchForm {
            title: "<unsafe>".into(),
            scope: Some("mine".into()),
            csrf_token: None,
        };
        let automatic = (None, "");
        let result = render(
            17,
            &example,
            "secret",
            &[candidate],
            "",
            Some(&form),
            automatic,
        )
        .0;
        assert!(result.contains(r#"name="scope" value="mine" checked"#));
        assert!(result.contains(r#"name="title" value="&lt;unsafe&gt;""#));
        assert!(result.contains(r#"name="target_id" value="53""#));
        assert!(result.contains(r#"href="/books/53">&lt;unsafe&gt;</a>"#));
        assert!(!result.contains("<unsafe>"));
    }
}
