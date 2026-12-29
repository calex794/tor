//! S020: active Book member origin language, release year and catalog section.
use super::{book_metadata_import::cover::ImportFeedback, deny, session_user, AuthState};
use crate::{auth_cookies::private_response, guest_reading_pilot::GuestReadingPilot, pages};
use axum::{
    extract::{DefaultBodyLimit, Form, OriginalUri, Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{Html, Redirect, Response},
    routing::get,
    Router,
};
use serde::Deserialize;
use std::fmt::Write as _;
mod chapter_order;
mod delayed_publication;
mod guest_reading;
mod opening_pause;
use tor_books::{
    repositories::postgres::{ManagedOriginMetadata, OriginFields},
    services::authoring::{AuthorError, DiscoveryFields},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OriginForm {
    original_language: String,
    release_year: String,
    catalog_section: String,
    // Old origin-only forms omit these; a complete set opts into the
    // atomic discovery metadata update without losing legacy label values.
    author_name: Option<String>,
    genres: Option<String>,
    tags: Option<String>,
    fandoms: Option<String>,
    expected_revision: i64,
    csrf_token: Option<String>,
}

pub(super) fn router() -> Router<AuthState> {
    Router::new()
        .route(
            "/me/books/{id}/settings/origin",
            get(edit)
                .post(save)
                .layer(DefaultBodyLimit::max(256 * 1024)),
        )
        .route("/me/books/{id}/settings", get(index))
        .merge(super::book_lifecycle::router())
        .merge(super::book_access_level::router())
        .merge(chapter_order::router())
        .merge(delayed_publication::router())
        .merge(guest_reading::router())
}

pub(super) fn form(book_id: i64, book: &ManagedOriginMetadata, csrf: &str) -> String {
    let year = book
        .release_year
        .map(|value| value.to_string())
        .unwrap_or_default();
    let language = pages::escape_html(&book.original_language);
    let mut sections = String::new();
    for (code, name) in [
        ("", "Выбрать позже"),
        ("novels/chinese", "Китайские новеллы"),
        ("novels/korean", "Корейские новеллы"),
        ("novels/japanese", "Японские новеллы"),
        ("novels/english", "Английские новеллы"),
        ("novels/original", "Авторские произведения"),
        ("fanfic/translated", "Переводы фанфиков"),
    ] {
        let selected = if book.catalog_section == code {
            " selected"
        } else {
            ""
        };
        write!(
            sections,
            "<option value=\"{code}\"{selected}>{name}</option>"
        )
        .expect("String");
    }
    format!(
        r#"<form class="auth-form" method="post"
          action="/me/books/{book_id}/settings/origin">
        <input type="hidden" name="csrf_token" value="{}">
        <input type="hidden" name="expected_revision" value="{}">
        <label for="s020-language">Язык оригинала (например, zh, en)</label>
        <input id="s020-language" name="original_language" maxlength="32"
          pattern="[A-Za-z-]*" value="{}">
        <label for="s020-year">Год выпуска</label>
        <input id="s020-year" name="release_year" maxlength="4"
          inputmode="numeric" pattern="[0-9]{{4}}" value="{}">
        <label for="s020-section">Раздел каталога</label>
        <select id="s020-section" name="catalog_section">{sections}</select>
        <h2>Автор и темы книги</h2>
        <p>До 16 значений через запятую для каждого поля (до 200 символов на значение).
        Названия тем можно менять, не перепубликуя главы.</p>
        <label for="s020-author">Автор произведения</label>
        <input id="s020-author" name="author_name" maxlength="160" value="{}">
        <label for="s020-genres">Жанры</label>
        <input id="s020-genres" name="genres" maxlength="3232" value="{}">
        <label for="s020-tags">Теги</label>
        <input id="s020-tags" name="tags" maxlength="3232" value="{}">
        <label for="s020-fandoms">Фэндомы</label>
        <input id="s020-fandoms" name="fandoms" maxlength="3232" value="{}">
        <button class="button" type="submit">Сохранить сведения</button>
        <button type="reset" class="ui-button ui-button--ghost">Отменить изменения</button></form>"#,
        pages::escape_html(csrf),
        book.revision,
        language,
        year,
        pages::escape_html(&book.author_name),
        pages::escape_html(&book.genres.join(", ")),
        pages::escape_html(&book.tags.join(", ")),
        pages::escape_html(&book.fandoms.join(", ")),
    )
}

fn render(book_id: i64, book: &ManagedOriginMetadata, csrf: &str) -> Html<String> {
    let fields = form(book_id, book, csrf);
    let content = format!(
        r#"<div class="author-editor__panel">
        <h1>Сведения об оригинале «{}»</h1>
        <p>Язык оригинала, год и раздел каталога не меняют язык перевода,
        публикацию, доступ к главам и покупки.</p>
        {fields}<p><a href="/me/books/{book_id}/settings">Все настройки книги</a></p>
        </div>"#,
        pages::escape_html(&book.title),
    );
    pages::private_account_layout(
        "Сведения об оригинале",
        "Редактирование книги.",
        &pages::account_workspace(
            &format!("/me/books/{book_id}/settings/origin"),
            csrf,
            "author-workspace author-editor",
            &content,
        ),
    )
}

pub(super) async fn edit(
    State(state): State<AuthState>,
    Path(book_id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    };
    let book = match state
        .authoring
        .manageable_origin_metadata(actor, book_id)
        .await
    {
        Ok(Some(book)) => book,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    private_response(render(book_id, &book, &csrf), &cookies)
}

pub(super) async fn save(
    State(state): State<AuthState>,
    Path(book_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<OriginForm>,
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
    let discovery = match (
        form.author_name.as_deref(),
        form.genres.as_deref(),
        form.tags.as_deref(),
        form.fandoms.as_deref(),
    ) {
        (None, None, None, None) => None,
        (Some(author_name), Some(genres), Some(tags), Some(fandoms)) => Some(DiscoveryFields {
            author_name,
            genres,
            tags,
            fandoms,
        }),
        _ => return deny(StatusCode::BAD_REQUEST),
    };
    let result = if let Some(discovery) = discovery {
        state
            .authoring
            .update_origin_and_discovery(
                actor,
                book_id,
                form.expected_revision,
                OriginFields {
                    language: &form.original_language,
                    year: &form.release_year,
                    section: &form.catalog_section,
                },
                discovery,
            )
            .await
    } else {
        state
            .authoring
            .update_origin_metadata(
                actor,
                book_id,
                form.expected_revision,
                &form.original_language,
                &form.release_year,
                &form.catalog_section,
            )
            .await
    };
    match result {
        Ok(_) => private_response(
            Redirect::to(&format!("/me/books/{book_id}/settings#bp-origin")),
            &[],
        ),
        Err(AuthorError::Conflict) => deny(StatusCode::CONFLICT),
        Err(AuthorError::Invalid) => deny(StatusCode::BAD_REQUEST),
        Err(AuthorError::Missing | AuthorError::Forbidden) => deny(StatusCode::NOT_FOUND),
        Err(AuthorError::Unavailable) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[derive(Default)]
struct Properties {
    titles: String,
    description: String,
    origin: String,
    sources: String,
    cover: String,
    guest: String,
    price: String,
    opening: String,
    owner: bool,
    age_editor: bool,
    cover_default: bool,
}

/// Native fragment navigation: the properties page and the promo page share one
/// horizontal bar; the existing account sidebar remains the only vertical menu.
pub(super) fn properties_tabs(id: i64, promo: bool) -> String {
    let prefix = if promo {
        format!("/me/books/{id}/settings")
    } else {
        String::new()
    };
    let mut tabs = String::from(r#"<nav class="bp-tabs" aria-label="Разделы свойств книги">"#);
    for (pane, label) in [
        ("main", "Основное"),
        ("cover", "Обложка"),
        ("origin", "Оригинал и источники"),
        ("access", "Доступ и цены"),
        ("release", "Публикация"),
        ("team", "Команда и права"),
        ("status", "Статус"),
    ] {
        write!(
            tabs,
            r#"<a data-bp-tab="{pane}" href="{prefix}#bp-{pane}">{label}</a>"#
        )
        .expect("String");
    }
    let current = if promo {
        r#" aria-current="page""#
    } else {
        ""
    };
    write!(
        tabs,
        r#"<a data-bp-tab="promo" href="/me/books/{id}/settings/related"{current}>Промо</a></nav>"#
    )
    .expect("String");
    tabs
}

fn render_index(id: i64, title: &str, csrf: &str, data: Properties) -> Html<String> {
    let Properties {
        titles,
        description,
        origin,
        sources,
        cover,
        guest,
        price,
        opening,
        owner,
        age_editor,
        cover_default,
    } = data;
    let role = if owner {
        "Владелец"
    } else {
        "Участник команды · цены и гостевое чтение настраивает владелец"
    };
    let age = if age_editor {
        format!(r#"<a href="/me/books/{id}/settings/access-level">Возрастной уровень книги</a>"#)
    } else {
        String::new()
    };
    let cover = if owner && !cover.is_empty() {
        cover
    } else {
        r#"<div class="book-section-card"><h2>Основная обложка</h2><p>Загрузка обложки недоступна.</p></div>"#.to_owned()
    };
    let (schedule, rights, deletion) = if owner {
        (
            format!(
                r#"<a href="/me/books/{id}/settings/chapter-order">Порядок глав</a>
                <a href="/me/books/{id}/settings/chapter-order#bulk-free-schedule">Отложить несколько глав</a>
                <a href="/me/books/{id}/settings/chapter-order#bulk-schedule-change">Перенести или отменить отложку группы</a>
                <a href="/me/books/{id}/settings/chapter-order#bulk-free-publish">Опубликовать несколько глав</a>
                <a href="/me/books/{id}/settings/chapter-order#bulk-draft-archive">Архив черновиков</a>"#
            ),
            format!(r#"<a href="/me/books/{id}/settings/ownership">Владелец и доли доходов</a>"#),
            format!(
                r#"<a class="bp-danger" href="/me/books/{id}/settings/delete">Удаление книги</a>"#
            ),
        )
    } else {
        (String::new(), String::new(), String::new())
    };
    let restricted = if guest.is_empty() && price.is_empty() && age.is_empty() {
        "<p>Настройки доступа и цены доступны владельцу.</p>"
    } else {
        ""
    };
    let content = format!(
        r##"<section class="me-page author-workspace author-editor bp author-covers-page"><div class="container account-layout">{navigation}
        <div class="account-main"><header class="ui-page-header ui-page-header--stackable book-settings-header"><div class="ui-page-header__content">
        <h1 class="ui-page-header__title">Свойства книги</h1>
        <p class="ui-page-header__text">{title} · №{id}</p><small>{role}</small></div>
        <div class="ui-page-header__actions"><a class="ui-button ui-button--ghost" href="/me/books/{id}">К книге</a></div></header>
        <div class="bp-layout" data-bp-default="{default_pane}">{tabs}<div class="bp-sections">
        <section id="bp-main" class="book-section-card"><h2>Названия и аннотация</h2>
        <h3>Названия книги</h3>{titles}
        <h3>Аннотация книги</h3>{description}</section>
        <section id="bp-cover">{cover}</section>
        <section id="bp-origin" class="book-section-card"><h2>Оригинал и источники</h2>
        {origin}<div class="bp-source-fields"><h3>Ссылки на источники</h3>{sources}</div></section>
        <section id="bp-access" class="book-section-card"><h2>Доступ и цены</h2>{restricted}{age}{guest}{price}</section>
        <section id="bp-release" class="book-section-card"><h2>Публикация</h2>
        <div class="bp-links"><a href="/me/books/{id}/settings/project-status">Состояние работы</a>
        <a href="/me/books/{id}/settings/delayed-publication">Отложенная публикация</a>{schedule}</div>{opening}</section>
        <section id="bp-team" class="book-section-card"><h2>Команда и права</h2>
        <div class="bp-links"><a href="/me/teams">Мои команды</a>{rights}</div></section>
        <section id="bp-status" class="book-section-card"><h2>Статус и удаление</h2>
        <div class="bp-links"><a href="/me/books/{id}/settings/lifecycle">Жизненный цикл</a>{registration}{deletion}</div></section>
        </div></div></div></div></section>"##,
        navigation = pages::account_navigation(&format!("/me/books/{id}/settings"), csrf),
        tabs = properties_tabs(id, false),
        default_pane = if cover_default { "cover" } else { "main" },
        registration = if owner {
            format!(r#"<a href="/me/books/{id}/registration-status">Статус регистрации</a>"#)
        } else {
            String::new()
        },
        title = pages::escape_html(title)
    );
    pages::private_account_layout("Свойства книги", "Настройки книги", &content)
}

pub(super) async fn index(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    OriginalUri(uri): OriginalUri,
    Query(feedback): Query<ImportFeedback>,
    headers: HeaderMap,
    pilot: Option<axum::Extension<GuestReadingPilot>>,
) -> Response {
    // The historical cover URL remains an owner-only alias of the same view.
    let cover_alias = uri.path().ends_with("/settings/covers");
    if cover_alias && !state.cover_upload_enabled {
        return deny(StatusCode::NOT_FOUND);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    };
    let cover_book = if state.cover_upload_enabled {
        match state.authoring.owned_book(actor, id).await {
            Ok(book) => book,
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    } else {
        None
    };
    if cover_alias && cover_book.is_none() {
        return deny(StatusCode::NOT_FOUND);
    }
    let book = match state.authoring.manageable_origin_metadata(actor, id).await {
        Ok(Some(book)) => book,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = tor_accounts::services::security::session_token_digest(&token);
    let pilot_enabled = guest_reading::pilot_enabled(&state, pilot, id);
    let guest = match if pilot_enabled {
        state.authoring.manageable_guest_reading(&digest, id).await
    } else {
        state
            .authoring
            .preparable_guest_reading(actor, &digest, id)
            .await
    } {
        Ok(guest) => guest,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let price = match state.authoring.owned_chapter_price_default(actor, id).await {
        Ok(price) => price,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    let owner = price.is_some();
    let volume = if owner && state.checkout.batch_volume_discount_enabled() {
        match state.authoring.owned_volume_discount(actor, id).await {
            Ok(Some(volume)) => Some(volume),
            Ok(None) => return deny(StatusCode::NOT_FOUND),
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    } else {
        None
    };
    let price_form = price.map_or_else(String::new, |value| {
        super::author_price_defaults::book_form(id, value, volume, &csrf)
    });
    let mut opening = String::new();
    if owner {
        match state.authoring.owned_paid_opening_form(&digest, id).await {
            Ok(view) => {
                opening.push_str(&super::author_opening_settings::book_form(id, view, &csrf))
            }
            Err(AuthorError::Missing | AuthorError::Forbidden) => {
                return deny(StatusCode::NOT_FOUND);
            }
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
        match state
            .authoring
            .owned_paid_opening_draft_pause(&digest, id)
            .await
        {
            Ok(Some(pause)) => opening.push_str(&opening_pause::render(pause)),
            Ok(None) => {}
            Err(AuthorError::Missing | AuthorError::Forbidden) => {
                return deny(StatusCode::NOT_FOUND);
            }
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    }
    let guest_section = guest.map_or_else(String::new, |policy| {
        guest_reading::render_form(id, policy, &csrf, pilot_enabled)
    });
    let description = match state.authoring.manageable_book_description(actor, id).await {
        Ok(Some(value)) => super::book_description::form(id, &value, &csrf),
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    // The title repository authorizes active translators and moderators too.
    let titles = match state.authoring.owned_book_titles(actor, id).await {
        Ok(Some(value)) => super::book_titles::form(id, &value, &csrf),
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let links = match state
        .authoring
        .manageable_book_source_links(actor, id)
        .await
    {
        Ok(Some(links)) => links,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let cover = match cover_book {
        Some(book) if owner => {
            match super::book_metadata_import::cover::owner_panel(
                &state, actor, &book, &links, &csrf, &feedback,
            )
            .await
            {
                Ok(panel) => panel,
                Err(status) => return deny(status),
            }
        }
        _ => String::new(),
    };
    let has_cover_editor = !cover.is_empty();
    let data = Properties {
        titles,
        description,
        origin: form(id, &book, &csrf),
        sources: super::book_sources::form(id, &links, &csrf),
        cover,
        guest: guest_section,
        price: price_form,
        opening,
        owner,
        age_editor: state.age_editor_enabled,
        cover_default: cover_alias,
    };
    let mut response = private_response(render_index(id, &book.title, &csrf, data), &cookies);
    if has_cover_editor {
        response.headers_mut().insert(
            "content-security-policy",
            HeaderValue::from_static(
                "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
            ),
        );
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s020_origin_form_escapes_book_title_and_has_no_publication_switch() {
        let book = ManagedOriginMetadata {
            title: "<script>alert(1)</script>".into(),
            original_language: "zh".into(),
            release_year: Some(2024),
            catalog_section: "novels/chinese".into(),
            author_name: "Автор \"<Script>\"".into(),
            genres: vec!["фэнтези".into(), "магия".into()],
            tags: vec!["перевод".into()],
            fandoms: vec!["наруто".into()],
            revision: 3,
        };
        let page = render(42, &book, "csrf").0;
        assert!(page.contains("&lt;script&gt;"));
        assert!(!page.contains("<script>alert(1)</script>"));
        assert!(page.contains("name=\"expected_revision\" value=\"3\""));
        assert!(page.contains("value=\"novels/chinese\" selected"));
        assert!(page.contains("name=\"author_name\""));
        assert!(page.contains("name=\"genres\""));
        assert!(page.contains("name=\"tags\""));
        assert!(page.contains("name=\"fandoms\""));
        assert!(page.contains("&quot;&lt;Script&gt;&quot;"));
        assert!(!page.contains("\"<Script>\""));
        assert!(!page.contains("name=\"visibility\""));
        assert!(!page.contains("name=\"access_level\""));
        assert!(!page.contains("name=\"target_language\""));
    }

    #[test]
    fn s020_member_index_has_safe_links_and_escaped_title() {
        let html = render_index(
            42,
            "<script>unsafe</script>",
            "csrf",
            Properties {
                titles: "<form action=\"/me/books/42/settings/titles\"></form>".into(),
                description: "<form action=\"/me/books/42/description\"></form>".into(),
                origin: "<form action=\"/me/books/42/settings/origin\"></form>".into(),
                sources: "<form action=\"/me/books/42/settings/sources\"></form>".into(),
                ..Properties::default()
            },
        )
        .0;
        assert!(html.contains("Свойства книги"));
        assert!(!html.contains("/me/books/42/settings/ownership"));
        assert!(!html.contains("/me/books/42/settings/delete"));
        assert!(!html.contains("/me/books/42/settings/covers"));
        assert!(html.contains("&lt;script&gt;"));
        assert!(!html.contains("<script>"));
        for path in [
            "/me/books/42/settings/titles",
            "/me/books/42/description",
            "/me/books/42/settings/sources",
            "/me/books/42/settings/origin",
            "/me/books/42/settings/project-status",
            "/me/books/42/settings/related",
            "/me/books/42/settings/lifecycle",
        ] {
            assert!(html.contains(path));
        }
        assert!(!html.contains("name=\"guest_read_mode\""));
        assert!(!html.contains("/me/books/42/publish"));
        assert!(!html.contains("/me/books/42/chapters"));
        assert!(!html.contains("/me/books/42/settings/access-level"));
        let enabled = render_index(
            42,
            "Safe title",
            "csrf",
            Properties {
                owner: true,
                cover: crate::author_chapter_pages::cover_form(
                    &tor_books::services::authoring::OwnedBook {
                        id: 42,
                        title: "Safe title".into(),
                    },
                    "csrf",
                    None,
                    false,
                ),
                age_editor: true,
                ..Properties::default()
            },
        )
        .0;
        assert!(enabled.contains("/me/books/42/settings/ownership"));
        assert!(!enabled.contains("class=\"bp-index\""));
        assert_eq!(enabled.matches("class=\"bp-tabs\"").count(), 1);
        assert_eq!(enabled.matches("data-bp-tab=").count(), 8);
        assert!(enabled.contains("data-bp-default=\"main\""));
        assert!(
            enabled.contains(r#"data-bp-tab="promo" href="/me/books/42/settings/related">Промо"#)
        );
        let origin = enabled
            .split("id=\"bp-origin\"")
            .nth(1)
            .unwrap()
            .split("</section>")
            .next()
            .unwrap();
        assert!(!origin.contains("/settings/related"));
        assert_eq!(enabled.matches("data-cover-picker-input").count(), 1);
        assert!(enabled.contains(r#"action="/me/books/42/cover""#));
        assert!(enabled.contains(r#"for="cover-file""#));
        assert!(!html.contains("data-cover-picker-input"));
        assert!(enabled.find("id=\"bp-main\"").unwrap() < enabled.find("id=\"bp-cover\"").unwrap());
        assert!(
            enabled.find("id=\"bp-cover\"").unwrap() < enabled.find("id=\"bp-origin\"").unwrap()
        );
        assert!(enabled.contains("/me/books/42/settings/delete"));
        assert!(enabled.contains("/me/books/42/settings/access-level"));
    }
}
