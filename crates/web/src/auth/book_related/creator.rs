//! Owner-only creator shelf. Native checkboxes submit one revision, even without JS.
use super::{deny, error_response, pages, private_response, session_user, AuthState};
use axum::{
    extract::{Form, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
};
use std::{collections::HashMap, fmt::Write};
use tor_books::repositories::postgres::CreatorPromo;

pub(super) fn fields(book: i64, data: &CreatorPromo, csrf: &str) -> String {
    let checked = if data.enabled { " checked" } else { "" };
    let mut options = String::new();
    for (key, label) in [
        ("popular", "По популярности"),
        ("new", "Новые книги"),
        ("random", "Случайные книги"),
        ("pool", "Случайные из собственного пула"),
    ] {
        let selected = if data.mode == key { " selected" } else { "" };
        write!(
            options,
            r#"<option value="{key}"{selected}>{label}</option>"#
        )
        .expect("String");
    }
    let mut choices = String::new();
    let mut count = 0;
    for (id, name, chosen) in &data.choices {
        let mark = if *chosen { " checked" } else { "" };
        count += usize::from(*chosen);
        write!(
            choices,
            r#"<label data-pool-row data-id="{id}"><input type="checkbox" name="pool_{id}" value="1"{mark}>
            <span><strong>{}</strong> <small>№{id}</small></span></label>"#,
            pages::escape_html(name)
        )
        .expect("String");
    }
    if choices.is_empty() {
        choices.push_str("<p>Нет доступных книг для добавления.</p>");
    }
    format!(
        r#"<form method="post" class="auth-form bp-creator" action="/me/books/{book}/settings/related"
            data-property-save-form data-creator-promo>
        <input type="hidden" name="csrf_token" value="{}">
        <input type="hidden" name="revision" value="{}">
        <label class="bp-switch-row"><span>Другие книги переводчика</span>
        <input type="checkbox" name="enabled" value="on"{checked}><span class="bp-switch" aria-hidden="true"></span></label>
        <div class="bp-creator-settings">
        <label class="bp-float-field bp-select-field"><select class="ui-select" name="mode">{options}</select>
        <span>Порядок подбора</span></label>
        <div class="bp-creator-pool">
        <p>В пуле: <output data-pool-count>{count}</output></p>
        <details><summary>+ Добавить книги</summary>
        <div data-pool-tools hidden>
        <input class="ui-input" type="search" placeholder="Название или ID" aria-label="Найти среди моих книг">
        <button class="ui-button ui-button--ghost" type="button">Добавить найденные</button></div>
        <div class="bp-pool-choices">{choices}</div></details>
        <div data-pool-cards></div>
        </div></div>
        <div class="ui-form-actions">
        <button type="submit" class="ui-button" data-property-save>Сохранить</button>
        <button type="reset" class="ui-button ui-button--ghost">Отменить изменения</button>
        </div></form>"#,
        pages::escape_html(csrf),
        data.revision,
    )
}

pub(super) async fn save(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Form(mut form): Form<HashMap<String, String>>,
) -> Response {
    let csrf = form.remove("csrf_token").unwrap_or_default();
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &csrf) {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    match state.authoring.owned_book(actor, id).await {
        Ok(Some(_)) => {}
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(error) => return error_response(error),
    }
    let Some(revision) = form.remove("revision").and_then(|v| v.parse::<i64>().ok()) else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let enabled = match form.remove("enabled").as_deref() {
        Some("on") => true,
        None => false,
        _ => return deny(StatusCode::BAD_REQUEST),
    };
    let mode = form.remove("mode").unwrap_or_default();
    let mut pool = Vec::new();
    for (key, value) in form {
        let Some(target) = key
            .strip_prefix("pool_")
            .and_then(|v| v.parse::<i64>().ok())
        else {
            return deny(StatusCode::BAD_REQUEST);
        };
        if value != "1" {
            return deny(StatusCode::BAD_REQUEST);
        }
        pool.push(target);
    }
    match state
        .authoring
        .save_creator_promo(actor, id, revision, enabled, &mode, &pool)
        .await
    {
        Ok(()) => private_response(
            Redirect::to(&format!("/me/books/{id}/settings/related")),
            &[],
        ),
        Err(error) => error_response(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_keeps_saved_pool_and_escapes_titles() {
        let data = CreatorPromo {
            revision: 3,
            enabled: false,
            mode: "pool".into(),
            choices: vec![(81, "<unsafe>".into(), true)],
        };
        let html = fields(7, &data, "secret");
        assert_eq!(html.matches("<option ").count(), 4);
        assert!(html.contains(r#"value="pool" selected"#));
        assert!(html.contains(r#"name="pool_81" value="1" checked"#));
        assert!(html.contains(r#"name="revision" value="3""#));
        assert!(!html.contains("<unsafe>"));
    }
}
