//! Shared SSR library workspace for shelf, friend and package pages.
use super::{escape_html, layout, navigation};
use axum::response::Html;
use tor_reading::services::library::shelf::LibraryNavigationCounts;

// All library tabs use this same SSR workspace. A deep link must have
// a deterministic return to Account Home, without a browser-history script.
pub(super) fn workspace(
    title: &str,
    nav: &str,
    availability: (bool, bool),
    toolbar: &str,
    main: &str,
    selected: &str,
) -> String {
    let (purchased_available, layers_available) = availability;
    let purchased_link = if purchased_available {
        let current = match selected {
            "purchases" => "page",
            "swap" => "location",
            _ => "",
        };
        auxiliary_link("/me/purchases", "Мои приобретения", current)
    } else {
        String::new()
    };
    let layers_link = if layers_available {
        auxiliary_link(
            "/me/library/layers",
            "Мои пакеты доступа",
            if selected == "layers" { "page" } else { "" },
        )
    } else {
        String::new()
    };
    let action = if matches!(
        selected,
        "shared" | "layers" | "purchases" | "archive" | "swap"
    ) {
        r#"<a class="ui-button ui-button--ghost" href="/me/library">Моя библиотека</a>"#
    } else {
        r#"<a class="button button--small" href="/catalog">Найти книгу</a>"#
    };
    let title = escape_html(title);
    let extra_class = if selected == "purchases" {
        " paid-library"
    } else {
        ""
    };
    format!(
        r#"<section class="section library-v2{extra_class}"><div class="container library-shell">
        <div class="library-v10__layout">
        <aside class="library-v10__sidebar" aria-label="Меню библиотеки">
        <a class="ui-button ui-button--ghost library-account-back" href="/me"><span aria-hidden="true">←</span> Личный кабинет</a>
        <input class="workspace-nav-toggle__input" type="checkbox" id="library-workspace-nav-toggle" aria-label="Показать разделы библиотеки" aria-controls="library-workspace-nav">
        <label class="workspace-nav-toggle__label" for="library-workspace-nav-toggle"><span class="workspace-nav-toggle__current">{title}</span><span class="workspace-nav-toggle__action">Разделы</span></label>
        <div class="library-v10__nav-body" id="library-workspace-nav">
        <nav class="library-tabs" aria-label="Разделы библиотеки">{nav}</nav>
        <div class="library-quick-links">{purchased_link}{layers_link}</div></div></aside>
        <div class="library-v10__main"><div class="library-topline"><h1>{title}</h1><div class="library-top-actions">{action}</div></div>
        {toolbar}<div class="library-v10__results">{main}</div></div>
        </div></div></section>"#
    )
}

fn auxiliary_link(href: &str, label: &str, current: &str) -> String {
    let current = match current {
        "page" => r#" aria-current="page""#,
        "location" => r#" aria-current="location""#,
        _ => "",
    };
    format!(r#"<a class="library-tab" href="{href}"{current}>{label}</a>"#)
}

pub(crate) fn empty_state(title: &str, description: &str, href: &str, label: &str) -> String {
    let (title, description, href, label) = (
        escape_html(title),
        escape_html(description),
        escape_html(href),
        escape_html(label),
    );
    format!(
        r#"<div class="library-onboarding"><div class="library-onboarding__art" aria-hidden="true"><span></span><span></span><span></span></div><h2>{title}</h2><p>{description}</p><a class="button" href="{href}">{label}</a></div>"#
    )
}

pub(crate) fn friend_recommendations(
    content: &str,
    counts: Option<&LibraryNavigationCounts>,
    availability: (bool, bool),
) -> Html<String> {
    let nav = navigation::attach_counts(navigation::render("shared", None), counts);
    let main = if content.is_empty() {
        empty_state(
            "Рекомендаций пока нет",
            "Здесь появятся книги, которыми с вами поделятся друзья. Рекомендации не открывают доступ к платным главам.",
            "/catalog",
            "Найти книгу",
        )
    } else {
        format!(
            r#"<p class="library-share-note">Рекомендации не открывают доступ к платным главам.</p><div class="library-share-list">{content}</div>"#
        )
    };
    layout(
        "Рекомендации друзей",
        "Рекомендации книг друзей",
        &workspace(
            "Рекомендации друзей",
            &nav,
            availability,
            "",
            &main,
            "shared",
        ),
    )
}

pub(crate) fn secondary_page(
    title: &str,
    description: &str,
    selected: &str,
    main: &str,
    availability: (bool, bool),
    counts: Option<&LibraryNavigationCounts>,
) -> Html<String> {
    let nav = navigation::attach_counts(navigation::render(selected, None), counts);
    layout(
        title,
        description,
        &workspace(title, &nav, availability, "", main, selected),
    )
}
