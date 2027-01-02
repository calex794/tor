//! S020: active Book member origin language, release year and catalog section.
use super::{book_metadata_import::cover::ImportFeedback, deny, session_user, AuthState};
use crate::{auth_cookies::private_response, guest_reading_pilot::GuestReadingPilot, pages};
use axum::{
    extract::{DefaultBodyLimit, Form, OriginalUri, Path, Query, State},
    http::{HeaderMap, StatusCode},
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
mod properties;
mod team;
use properties::{render_index, Properties};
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
    source_revision: Option<i64>,
    source_url: Option<String>,
    extra_source_1: Option<String>,
    extra_source_2: Option<String>,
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

fn fields(book: &ManagedOriginMetadata) -> String {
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
        // A disabled first submit control prevents implicit submission with or without JS.
        r#"<input type="submit" disabled hidden aria-hidden="true" tabindex="-1" data-explicit-submit-guard>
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
        <input id="s020-genres" name="genres" maxlength="3232" value="{}" autocomplete="off">
        <label for="s020-tags">Теги</label>
        <input id="s020-tags" name="tags" maxlength="3232" value="{}" autocomplete="off">
        <label for="s020-fandoms">Фэндомы</label>
        <input id="s020-fandoms" name="fandoms" maxlength="3232" value="{}" autocomplete="off">
        "#,
        book.revision,
        language,
        year,
        pages::escape_html(&book.author_name),
        pages::escape_html(&book.genres.join(", ")),
        pages::escape_html(&book.tags.join(", ")),
        pages::escape_html(&book.fandoms.join(", ")),
    )
}

fn property_fields(book: &ManagedOriginMetadata) -> String {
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
        // A disabled first submit control prevents implicit submission with or without JS.
        r#"<input type="submit" disabled hidden aria-hidden="true" tabindex="-1" data-explicit-submit-guard>
        <input type="hidden" name="expected_revision" value="{}">
        <h2>Сведения об оригинале</h2>
        <div class="bp-origin-grid">
        <label class="bp-float-field"><input class="ui-input" id="s020-language" name="original_language" maxlength="32" pattern="[A-Za-z-]*" placeholder=" " value="{}"><span>Язык оригинала (zh, en)</span></label>
        <label class="bp-float-field"><input class="ui-input" id="s020-year" name="release_year" maxlength="4" inputmode="numeric" pattern="[0-9]{{4}}" placeholder=" " value="{}"><span>Год выпуска</span></label>
        <label class="bp-float-field bp-select-field"><select id="s020-section" class="ui-select" name="catalog_section">{sections}</select><span>Раздел каталога</span></label>
        </div>
        <label class="bp-float-field"><input class="ui-input" id="s020-author" name="author_name" maxlength="160" placeholder=" " value="{}"><span>Автор произведения</span></label>
        <div class="bp-origin-topics"><h2>Жанры, теги и фэндомы</h2>
        <p>До 16 значений через запятую для каждого поля (до 200 символов на значение).</p>
        <div class="bp-taxonomy-field" data-bp-tags><label for="s020-genres">Жанры</label><input class="ui-input" id="s020-genres" name="genres" maxlength="3232" value="{}" autocomplete="off"></div>
        <div class="bp-taxonomy-field" data-bp-tags><label for="s020-tags">Теги</label><input class="ui-input" id="s020-tags" name="tags" maxlength="3232" value="{}" autocomplete="off"></div>
        <div class="bp-taxonomy-field" data-bp-tags><label for="s020-fandoms">Фэндомы</label><input class="ui-input" id="s020-fandoms" name="fandoms" maxlength="3232" value="{}" autocomplete="off"></div>
        </div>
        "#,
        book.revision,
        language,
        year,
        pages::escape_html(&book.author_name),
        pages::escape_html(&book.genres.join(", ")),
        pages::escape_html(&book.tags.join(", ")),
        pages::escape_html(&book.fandoms.join(", ")),
    )
}

fn form(book_id: i64, book: &ManagedOriginMetadata, csrf: &str) -> String {
    format!(
        r#"<form class="auth-form" method="post" action="/me/books/{book_id}/settings/origin">
        <input type="hidden" name="csrf_token" value="{}">{}
        <button class="button" type="submit">Сохранить сведения</button>
        <button type="reset" class="ui-button ui-button--ghost">Отменить изменения</button></form>"#,
        pages::escape_html(csrf),
        fields(book),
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
    let links = match (
        form.source_revision,
        form.source_url.as_deref(),
        form.extra_source_1.as_deref(),
        form.extra_source_2.as_deref(),
    ) {
        (None, None, None, None) => None,
        (Some(revision), Some(primary), Some(extra1), Some(extra2)) => {
            Some((revision, [primary, extra1, extra2]))
        }
        _ => return deny(StatusCode::BAD_REQUEST),
    };
    let combined = links.is_some();
    let result = if let Some((revision, links)) = links {
        let Some(discovery) = discovery else {
            return deny(StatusCode::BAD_REQUEST);
        };
        state
            .authoring
            .update_origin_and_sources(
                actor,
                book_id,
                (form.expected_revision, revision),
                OriginFields {
                    language: &form.original_language,
                    year: &form.release_year,
                    section: &form.catalog_section,
                },
                discovery,
                links,
            )
            .await
    } else if let Some(discovery) = discovery {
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
        Ok(_) => {
            let destination = if combined {
                format!("/me/books/{book_id}/settings?tab=origin")
            } else {
                format!("/me/books/{book_id}/settings#bp-origin")
            };
            private_response(Redirect::to(&destination), &[])
        }
        Err(AuthorError::Conflict) => deny(StatusCode::CONFLICT),
        Err(AuthorError::Invalid) => deny(StatusCode::BAD_REQUEST),
        Err(AuthorError::Missing | AuthorError::Forbidden) => deny(StatusCode::NOT_FOUND),
        Err(AuthorError::Unavailable) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

/// The same header is used on properties and Promo so the tabs never move.
pub(super) fn properties_header(id: i64, title: &str) -> String {
    format!(
        r#"<header class="ui-page-header ui-page-header--stackable book-settings-header"><div class="ui-page-header__content">
        <h1 class="ui-page-header__title"><a class="bp-book-title" href="/books/{id}">{}</a></h1>
        </div></header>"#,
        pages::escape_html(title)
    )
}

/// Normal links select a server-rendered pane without a scrolling fragment.
/// Local navigation can enhance these links without reloading unsaved forms.
pub(super) fn properties_tabs(id: i64, promo: bool) -> String {
    let mut tabs = String::from(r#"<nav class="bp-tabs" aria-label="Разделы свойств книги">"#);
    for (pane, label) in [
        ("main", "Основное"),
        ("origin", "Источники"),
        ("access", "Доступ и цены"),
        ("release", "Публикация"),
        ("team", "Команда"),
    ] {
        write!(
            tabs,
            r#"<a data-bp-tab="{pane}" href="/me/books/{id}/settings?tab={pane}">{label}</a>"#
        )
        .expect("String");
    }
    let current = if promo { r#" aria-current="page""# } else { "" };
    write!(
        tabs,
        r#"<a data-bp-tab="promo" href="/me/books/{id}/settings/related"{current}>Промо</a></nav>"#
    )
    .expect("String");
    tabs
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
        Ok(None) if !cover_alias => {
            return properties::pending_price_index(&state, &headers, actor, id).await;
        }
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
        super::author_price_defaults::book_fields(value, volume)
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
        guest_reading::access_fields(policy, pilot_enabled)
    });
    let description = match state.authoring.manageable_book_description(actor, id).await {
        Ok(Some(value)) => super::book_description::main_fields(&value),
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    // The title repository authorizes active translators and moderators too.
    let titles = match state.authoring.owned_book_titles(actor, id).await {
        Ok(Some(value)) => super::book_titles::property_fields(&value),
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
    let age = if state.age_editor_enabled {
        match state.authoring.manageable_access_level(actor, id).await {
            Ok(Some(level)) if owner => super::book_access_level::access_fields(&level),
            Ok(Some(level)) => super::book_access_level::form(id, &level, &csrf, true),
            Ok(None) => String::new(),
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    } else {
        String::new()
    };
    let schedule_panel = match delayed_publication::panel(&state, actor, id, &csrf, owner).await {
        Ok(panel) => panel,
        Err(status) => return deny(status),
    };
    let has_cover_editor = !cover.is_empty();
    let queue = match delayed_publication::queue_form(&state, actor, id, &csrf, owner).await {
        Ok(queue) => queue,
        Err(status) => return deny(status),
    };
    let team = match team::load(&state, actor, &digest, id, owner, &csrf).await {
        Ok(panel) => panel,
        Err(status) => return deny(status),
    };
    let project = match state.authoring.manageable_project_status(actor, id).await {
        Ok(Some(value)) => super::book_project_status::property_form(id, &value, &csrf),
        Ok(None) => String::new(),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let ownership = if owner {
        use tor_books::repositories::owner_transfer::PgOwnerTransfer;
        match PgOwnerTransfer::new(state.accounts.pool().clone())
            .settings(actor, id)
            .await
        {
            Ok(Some(view)) => {
                let picker = match super::book_ownership_finance::invitations::picker(
                    &state,
                    actor,
                    id,
                    view.ownership_revision,
                    &csrf,
                    feedback.participant.as_deref(),
                )
                .await
                {
                    Ok(html) => html,
                    Err(status) => return deny(status),
                };
                super::book_ownership_finance::ownership_fields(id, &view, &csrf, &picker)
            }
            Ok(None) => String::new(),
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    } else {
        String::new()
    };
    let data = Properties {
        project,
        ownership,
        titles,
        description,
        origin: property_fields(&book),
        sources: super::book_sources::property_fields(&links),
        cover,
        guest: guest_section,
        price: price_form,
        opening,
        schedule_panel,
        queue,
        owner,
        team,
        age,
        cover_default: cover_alias,
        selected_tab: feedback.selected_tab(),
    };
    super::book_description::with_description_counter(
        private_response(render_index(id, &book.title, &csrf, data), &cookies),
        has_cover_editor,
    )
}

#[cfg(test)]
mod tests;
