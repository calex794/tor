//! Data and layout for the shared Book properties render; no permissions of its own.
use super::{deny, properties_header, properties_tabs, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    http::{HeaderMap, StatusCode},
    response::{Html, Response},
};
use tor_accounts::services::security::session_token_digest;

#[derive(Default)]
pub(super) struct Properties {
    pub(super) titles: String,
    pub(super) description: String,
    pub(super) origin: String,
    pub(super) sources: String,
    pub(super) cover: String,
    pub(super) guest: String,
    pub(super) price: String,
    pub(super) opening: String,
    pub(super) schedule_panel: String,
    pub(super) queue: String,
    pub(super) owner: bool,
    pub(super) project: String,
    pub(super) ownership: String,
    pub(super) team: String,
    pub(super) age: String,
    pub(super) cover_default: bool,
    pub(super) selected_tab: Option<&'static str>,
}

// Keep each existing mutation in its own form; no nested POSTs or simulated
// multi-request save. Both native and JS-enhanced tabs render actual DB data.
pub(super) fn render_index(id: i64, title: &str, csrf: &str, data: Properties) -> Html<String> {
    let Properties {
        titles,
        description,
        origin,
        sources,
        cover,
        guest,
        price,
        opening,
        schedule_panel,
        queue,
        owner,
        team,
        age,
        cover_default,
        selected_tab,
        project,
        ownership,
    } = data;
    let cover = if owner && !cover.is_empty() {
        cover
    } else {
        r#"<div class="bp-cover-unavailable"><p>Загрузка обложки недоступна.</p></div>"#.to_owned()
    };
    let (schedule, deletion) = if owner {
        (
            format!(
                r#"<p><a href="/me/books/{id}/settings/chapter-order">Управление порядком глав</a></p>"#
            ),
            format!(
                r#"<a class="ui-button ui-button--ghost bp-danger" href="/me/books/{id}/settings/delete">Удалить книгу</a>"#
            ),
        )
    } else {
        (String::new(), String::new())
    };
    let restricted = if owner {
        ""
    } else {
        "<p>Цены и гостевое чтение настраивает владелец.</p>"
    };
    let access = if owner && !price.is_empty() {
        access_form(id, csrf, &age, &guest, &price)
    } else {
        format!("{age}{guest}")
    };
    let content = format!(
        r##"<section class="me-page author-workspace author-editor bp author-covers-page"><div class="container account-layout">{navigation}
        <div class="account-main">{header}
        <div class="bp-layout" data-bp-default="{default_pane}">{tabs}<div class="bp-sections">
        <section id="bp-main" class="book-section-card" aria-label="Основное">
        <div class="bp-main-grid">
        <form class="auth-form bp-main-form" data-property-save-form method="post" action="/me/books/{id}/settings/titles">
        <input type="hidden" name="csrf_token" value="{csrf_value}">
        <div class="bp-main-names">{titles}</div>
        <div class="bp-main-description">{description}</div>
        <div class="ui-form-actions bp-main-actions"><button class="ui-button" type="submit" data-property-save>Сохранить</button>
        <button class="ui-button ui-button--ghost" type="reset">Отменить изменения</button></div></form>
        <div id="bp-cover" class="bp-cover-slot">{cover}</div></div></section>
        <section id="bp-origin" class="book-section-card" aria-label="Источники">
        <form class="auth-form" data-property-save-form method="post" action="/me/books/{id}/settings/origin">
        <input type="hidden" name="csrf_token" value="{csrf_value}">
        {origin}<div class="bp-origin-sources"><h2>Ссылки на источники</h2>{sources}</div>
        <div class="ui-form-actions"><button class="ui-button" type="submit" data-property-save>Сохранить</button>
        <button class="ui-button ui-button--ghost" type="reset">Отменить изменения</button></div></form></section>
        <section id="bp-access" class="book-section-card" aria-label="Доступ и цены">{restricted}{access}</section>
        <section id="bp-release" class="book-section-card" aria-label="Публикация">
        {project}{schedule_panel}{queue}{schedule}{opening}
        <div id="bp-status" class="ui-form-actions bp-publication-actions">{deletion}</div></section>
        <section id="bp-team" class="book-section-card" aria-label="Команда">
        {team}{ownership}</section>
        </div></div></div></div></section>"##,
        navigation = pages::account_navigation(&format!("/me/books/{id}/settings"), csrf),
        tabs = properties_tabs(id, false),
        csrf_value = pages::escape_html(csrf),
        default_pane = selected_tab.unwrap_or(if cover_default { "cover" } else { "main" }),
        header = properties_header(id, title),
    );
    pages::private_account_layout("Свойства книги", "Настройки книги", &content)
}

// Both normal and pending-removal views use the same V8 form and atomic save.
fn access_form(id: i64, csrf: &str, age: &str, guest: &str, price: &str) -> String {
    format!(
        r#"<form class="auth-form bp-access-form" data-access-form method="post" action="/me/books/{id}/settings/chapter-price">
<input type="hidden" name="csrf_token" value="{}">
<input type="hidden" name="access_save" value="true">
{age}{guest}{price}
<div class="ui-form-actions"><button class="ui-button" type="submit" data-access-save>Сохранить</button><button class="ui-button ui-button--ghost" type="reset">Отменить изменения</button></div></form>"#,
        pages::escape_html(csrf)
    )
}

/// Only the pricing pane remains editable during a verified pending removal.
/// The ordinary metadata GET stays closed, as do age/guest/schedule/member writes.
pub(super) async fn pending_price_index(
    state: &AuthState,
    headers: &HeaderMap,
    actor: i64,
    id: i64,
) -> Response {
    let Some(token) = state.cookies.session_token(headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    let view = match state.authoring.owner_book_view(actor, id, &digest).await {
        Ok(Some(view)) if view.lifecycle == "pending_deletion" => view,
        Ok(_) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let price = match state.authoring.owned_chapter_price_default(actor, id).await {
        Ok(Some(price)) => price,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let volume = if state.checkout.batch_volume_discount_enabled() {
        match state.authoring.owned_volume_discount(actor, id).await {
            Ok(Some(volume)) => Some(volume),
            Ok(None) => return deny(StatusCode::NOT_FOUND),
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    } else {
        None
    };
    match state.authoring.owner_book_view(actor, id, &digest).await {
        Ok(Some(current)) if current == view => {}
        Ok(_) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    let (csrf, cookies) = state.cookies.csrf_for_page(headers);
    let price = super::super::author_price_defaults::book_fields(price, volume);
    let form = access_form(id, &csrf, "", "", &price);
    let content = format!(
        r#"<section class="me-page author-workspace author-editor bp"><div class="container account-layout">{navigation}
        <div class="account-main">{header}<div class="bp-layout"><nav class="bp-tabs" aria-label="Разделы свойств книги">
        <a href="/me/books/{id}/settings?tab=access" aria-current="page">Доступ и цены</a></nav>
        <div class="bp-sections"><section id="bp-access" class="book-section-card" aria-label="Доступ и цены">
        <p>Книга ожидает удаления. Можно изменить цену по умолчанию и скидку, если она доступна. Другие свойства временно закрыты.</p>
        {form}<p><a href="/books/{id}">Вернуться к книге</a></p></section></div></div></div></div></section>"#,
        navigation = pages::account_navigation(&format!("/me/books/{id}/settings"), &csrf),
        header = properties_header(id, &view.title),
    );
    private_response(
        pages::private_account_layout("Свойства книги", "Настройки книги", &content),
        &cookies,
    )
}
