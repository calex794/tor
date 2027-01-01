//! Data and layout for the shared Book properties render; no permissions of its own.
use super::{properties_header, properties_tabs};
use crate::pages;
use axum::response::Html;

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
        format!(
            r#"<form class="auth-form bp-access-form" data-access-form method="post" action="/me/books/{id}/settings/chapter-price">
<input type="hidden" name="csrf_token" value="{}">
<input type="hidden" name="access_save" value="true">
{age}{guest}{price}
<div class="ui-form-actions"><button class="ui-button" type="submit" data-access-save>Сохранить</button><button class="ui-button ui-button--ghost" type="reset">Отменить изменения</button></div></form>"#,
            pages::escape_html(csrf)
        )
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
