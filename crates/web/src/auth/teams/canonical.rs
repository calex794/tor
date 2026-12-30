//! TEAM-02B / TEAM-04A: canonical public Team entry and member preview.
use super::{page, team_error, TeamState};
use crate::{auth_cookies::private_response, pages::escape_html};
use axum::{
    extract::{OriginalUri, Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::Response,
};
use serde::Deserialize;
use std::fmt::Write;
use tor_accounts::services::security::session_token_digest;
use tor_books::repositories::{
    translation_team_publication::{
        PgTeamPublication, TeamBookSort, TeamStorefront, TeamStorefrontQuery,
    },
    translation_teams::{PgTranslationTeams, TeamError, VisibleTeamAddress},
};

const PAGE_SIZE: i64 = 24;

#[derive(Default, Deserialize)]
pub(super) struct StorefrontQuery {
    search: Option<String>,
    sort: Option<String>,
    page: Option<i64>,
}

async fn viewer(s: &TeamState, headers: &HeaderMap) -> Result<Option<i64>, StatusCode> {
    let Some(token) = s.cookies.session_token(headers) else {
        return Ok(None);
    };
    s.accounts
        .active_session_user(&session_token_digest(&token))
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}

pub(super) async fn show(
    State(s): State<TeamState>,
    Path(slug): Path<String>,
    OriginalUri(uri): OriginalUri,
    Query(query): Query<StorefrontQuery>,
    headers: HeaderMap,
) -> Response {
    let actor = match viewer(&s, &headers).await {
        Ok(actor) => actor,
        Err(status) => return private_response(status, &[]),
    };
    let address = match PgTranslationTeams::new(s.accounts.pool().clone())
        .resolve_visible_slug(actor, &slug)
        .await
    {
        Ok(address) => address,
        Err(error) => return team_error(error),
    };
    let current_page = query.page.unwrap_or(1);
    let search = query.search.as_deref().unwrap_or("");
    let sort = match query.sort.as_deref().unwrap_or("recent") {
        "recent" => TeamBookSort::Recent,
        "likes" => TeamBookSort::Likes,
        "title" => TeamBookSort::Title,
        _ => return team_error(TeamError::Invalid),
    };
    let Some(offset) = current_page
        .checked_sub(1)
        .filter(|value| *value >= 0)
        .and_then(|value| value.checked_mul(PAGE_SIZE))
    else {
        return team_error(TeamError::Invalid);
    };
    if search.chars().count() > 200 || search.chars().any(char::is_control) {
        return team_error(TeamError::Invalid);
    }
    // Access is checked before redirecting. All redirects are same-origin.
    if slug != address.canonical_slug {
        let mut destination = format!("/teams/{}", address.canonical_slug);
        if let Some(q) = uri.query() {
            destination.push('?');
            destination.push_str(q);
        }
        let Ok(location) = HeaderValue::from_str(&destination) else {
            return team_error(TeamError::Invalid);
        };
        let mut response = private_response(StatusCode::MOVED_PERMANENTLY, &[]);
        response.headers_mut().insert(header::LOCATION, location);
        return response;
    }

    let digest = s
        .cookies
        .session_token(&headers)
        .map(|token| session_token_digest(&token));
    let public = if address.published {
        match PgTeamPublication::new(s.accounts.pool().clone())
            .public_storefront(
                address.team_id,
                digest.as_ref(),
                TeamStorefrontQuery {
                    search,
                    sort,
                    offset,
                    limit: PAGE_SIZE,
                },
            )
            .await
        {
            Ok(view) => Some(view),
            Err(error) => return team_error(error),
        }
    } else {
        None
    };
    page(
        &address.name,
        &render(&address, public.as_ref(), search, sort, current_page),
        &[],
    )
}

fn render(
    address: &VisibleTeamAddress,
    public: Option<&TeamStorefront>,
    search: &str,
    sort: TeamBookSort,
    current_page: i64,
) -> String {
    let slug = escape_html(&address.canonical_slug);
    let name = public.map_or(address.name.as_str(), |view| view.name.as_str());
    let description = public.map_or(address.description.as_str(), |view| {
        view.description.as_str()
    });
    let mut html = format!(
        r#"<section class="tor-public-page"><div class="container">
<header class="ui-page-header"><div class="ui-page-header__content">
<h1 class="ui-page-header__title">{}</h1>
<p class="ui-page-header__text">{}</p></div></header>
<section class="tor-public-panel" aria-label="Команда" data-team-storefront>"#,
        escape_html(name),
        escape_html(description)
    );
    if address.can_manage {
        write!(
            html,
            r#"<p><a class="ui-button ui-button--ghost" href="/me/teams/{}">Управление командой</a></p>"#,
            address.team_id
        )
        .expect("String");
    }
    if let Some(view) = public {
        write!(
            html,
            r#"<dl><dt>Публичные участники</dt><dd>{}</dd><dt>Книги</dt><dd>{}</dd><dt>Лайки</dt><dd>{}</dd></dl>
<h2>Книги команды</h2><form method="get" action="/teams/{slug}" class="auth-form">
<label>Поиск по названию или ID<input class="ui-input" name="search" maxlength="200" value="{}"></label>
<label>Сортировка<select class="ui-select" name="sort">"#,
            view.public_members,
            view.public_books,
            view.public_likes,
            escape_html(search)
        )
        .expect("String");
        let choices = [
            (TeamBookSort::Recent, "recent", "Новые"),
            (TeamBookSort::Title, "title", "Название"),
            (TeamBookSort::Likes, "likes", "Лайки"),
        ];
        for (choice, value, label) in choices {
            let selected = if choice == sort { " selected" } else { "" };
            write!(
                html,
                r#"<option value="{value}"{selected}>{label}</option>"#
            )
            .expect("String");
        }
        html.push_str(
            r#"</select></label><button class="ui-button" type="submit">Найти</button></form>"#,
        );
        if view.books.is_empty() {
            html.push_str("<p>Нет доступных книг по этому запросу.</p>");
        } else {
            html.push_str("<ul>");
            for book in &view.books {
                write!(
                    html,
                    r#"<li><a href="/books/{}">{}</a> · {} лайков</li>"#,
                    book.id,
                    escape_html(&book.title),
                    book.likes
                )
                .expect("String");
            }
            html.push_str("</ul>");
        }
        let total_pages = (view.matching_books.saturating_add(PAGE_SIZE - 1) / PAGE_SIZE).max(1);
        let sort_key = match sort {
            TeamBookSort::Recent => "recent",
            TeamBookSort::Likes => "likes",
            TeamBookSort::Title => "title",
        };
        write!(
            html,
            r#"<form method="get" action="/teams/{slug}" class="ui-form-actions" aria-label="Страницы книг">
<input type="hidden" name="search" value="{}"><input type="hidden" name="sort" value="{sort_key}">
<p>Страница {current_page} из {total_pages}</p>"#,
            escape_html(search)
        )
        .expect("String");
        if current_page > 1 {
            write!(
                html,
                r#"<button class="ui-button ui-button--ghost" name="page" value="{}" type="submit">Назад</button>"#,
                current_page.saturating_sub(1).min(total_pages)
            )
            .expect("String");
        }
        if current_page < total_pages {
            write!(
                html,
                r#"<button class="ui-button ui-button--ghost" name="page" value="{}" type="submit">Дальше</button>"#,
                current_page + 1
            )
            .expect("String");
        }
        html.push_str("</form>");
    } else {
        html.push_str("<p>Команда пока не опубликована. Этот предварительный просмотр доступен её участникам.</p>");
    }
    html.push_str("</section></div></section>");
    html
}
