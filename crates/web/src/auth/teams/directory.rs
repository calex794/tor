//! TEAM-08: server-rendered public Team discovery; native GET navigation.
use super::{page, team_error, TeamState};
use crate::pages::{book_card_parts::mini_cover, escape_html};
use axum::{
    extract::{Query, State},
    http::HeaderMap,
    response::Response,
};
use serde::Deserialize;
use std::{collections::HashSet, fmt::Write};
use tor_accounts::services::security::session_token_digest;
use tor_books::repositories::{
    cover_slots::PgCoverSlots,
    translation_team_publication::{
        PgTeamPublication, TeamDirectoryEntry, TeamDirectoryQuery, TeamDirectorySort,
        TEAM_DIRECTORY_PAGE_SIZE,
    },
    translation_teams::TeamError,
};

#[derive(Default, Deserialize)]
pub(super) struct DirectoryQuery {
    search: Option<String>,
    sort: Option<String>,
    view: Option<String>,
    page: Option<i64>,
}

#[derive(Clone, Copy)]
struct Options<'a> {
    search: &'a str,
    sort: TeamDirectorySort,
    view: &'static str,
    page: i64,
}

pub(super) async fn show(
    State(s): State<TeamState>,
    Query(query): Query<DirectoryQuery>,
    headers: HeaderMap,
) -> Response {
    let sort = match TeamDirectorySort::parse(query.sort.as_deref().unwrap_or("daily")) {
        Ok(sort) => sort,
        Err(error) => return team_error(error),
    };
    let view = match query.view.as_deref().unwrap_or("grid") {
        "grid" => "grid",
        "table" => "table",
        _ => return team_error(TeamError::Invalid),
    };
    let options = Options {
        search: query.search.as_deref().unwrap_or(""),
        sort,
        view,
        page: query.page.unwrap_or(1),
    };
    let digest = s
        .cookies
        .session_token(&headers)
        .map(|token| session_token_digest(&token));
    let mut teams = match PgTeamPublication::new(s.accounts.pool().clone())
        .public_directory(
            digest.as_ref(),
            TeamDirectoryQuery {
                search: options.search,
                sort: options.sort,
                page: options.page,
            },
        )
        .await
    {
        Ok(rows) => rows,
        Err(error) => return team_error(error),
    };
    let limit = TEAM_DIRECTORY_PAGE_SIZE as usize;
    let more = teams.len() > limit;
    teams.truncate(limit);
    // 16 teams x 6 previews <= the existing 100-ID cover projection bound.
    let ids: Vec<u64> = teams
        .iter()
        .flat_map(|team| team.previews.iter().map(|(id, _)| *id))
        .filter_map(|id| u64::try_from(id).ok())
        .collect();
    let covers = PgCoverSlots::new(s.accounts.pool().clone())
        .public_card_ids(&ids)
        .await
        .unwrap_or_default();
    // Public metadata still varies by live age permission: no shared cache.
    page(
        "Команды переводчиков",
        &render(&teams, &covers, s.media_enabled, options, more),
        &[],
    )
}

fn identity(team: &TeamDirectoryEntry, media: bool) -> String {
    let slug = escape_html(&team.slug);
    let name = escape_html(&team.name);
    let artwork = if media && team.has_cover {
        format!(
            r#"<img loading="lazy" decoding="async" src="/covers/teams/{}/cover.webp" alt="">"#,
            team.id
        )
    } else {
        r#"<span aria-hidden="true">Команда</span>"#.to_owned()
    };
    let recruitment = if team.pending_application {
        r#"<a class="ui-button ui-button--ghost ui-button--small" href="/me/teams#team-applications">Заявка на рассмотрении</a>"#.to_owned()
    } else if team.can_apply {
        format!(
            r#"<a class="ui-button ui-button--ghost ui-button--small" href="/teams/{slug}#team-recruitment">Вступить в команду</a>"#
        )
    } else {
        String::new()
    };
    format!(
        r#"<div class="team-directory__identity"><a class="team-directory__art" href="/teams/{slug}" aria-label="{name}">{artwork}</a><div><h2><a href="/teams/{slug}">{name}</a></h2><p>{}</p>{recruitment}</div></div>"#,
        escape_html(&team.description)
    )
}

fn previews(team: &TeamDirectoryEntry, covers: &HashSet<u64>) -> String {
    let mut html =
        String::from(r#"<div class="team-directory__previews" aria-label="Книги команды">"#);
    for (id, title) in &team.previews {
        let Ok(id) = u64::try_from(*id) else {
            continue;
        };
        let title = escape_html(title);
        write!(
            html,
            r#"<a href="/books/{id}" title="{title}" aria-label="{title}" data-team-preview-book="{id}">{}</a>"#,
            mini_cover(id, covers.contains(&id))
        )
        .expect("String");
    }
    write!(
        html,
        r#"</div><a class="team-directory__all" href="/teams/{}">Все книги команды</a>"#,
        escape_html(&team.slug)
    )
    .expect("String");
    html
}

fn render(
    teams: &[TeamDirectoryEntry],
    covers: &HashSet<u64>,
    media: bool,
    options: Options<'_>,
    more: bool,
) -> String {
    let search = escape_html(options.search);
    let sort = options.sort.key();
    let view = options.view;
    let current = options.page;
    let mut html = format!(
        r#"<section class="tor-public-page team-storefront team-directory"><div class="container">
<header class="ui-page-header"><div class="ui-page-header__content"><h1 class="ui-page-header__title">Команды переводчиков</h1><p class="ui-page-header__text">Команды с доступными опубликованными книгами.</p></div><div class="ui-form-actions"><a class="ui-button ui-button--ghost" href="/catalog">Каталог книг</a><a class="ui-button" href="/me/teams">Мои команды</a></div></header>
<form method="get" action="/teams" class="team-storefront__filters">
<label>Название команды<input class="ui-input" name="search" maxlength="200" value="{search}" placeholder="Найти команду"></label>
<label>Сортировка<select class="ui-select" name="sort">"#
    );
    for (value, label) in [
        ("daily", "Случайно за день"),
        ("books", "По числу книг"),
        ("likes", "По лайкам"),
        ("members", "По участникам"),
        ("recent", "Новые команды"),
        ("name", "По названию"),
    ] {
        let selected = if sort == value { " selected" } else { "" };
        write!(
            html,
            r#"<option value="{value}"{selected}>{label}</option>"#
        )
        .expect("String");
    }
    html.push_str(r#"</select></label><label>Вид<select class="ui-select" name="view">"#);
    for (value, label) in [("grid", "Плитка"), ("table", "Таблица")] {
        let selected = if view == value { " selected" } else { "" };
        write!(
            html,
            r#"<option value="{value}"{selected}>{label}</option>"#
        )
        .expect("String");
    }
    html.push_str(
        r#"</select></label><button class="ui-button" type="submit">Найти</button></form>"#,
    );
    if teams.is_empty() {
        html.push_str(
            r#"<div class="ui-empty-state"><h2>Команды не найдены</h2><p>Попробуйте изменить поиск.</p></div>"#,
        );
    } else if view == "table" {
        html.push_str(r#"<table class="team-directory__table" data-team-directory-view="table"><thead><tr><th scope="col">Команда</th><th scope="col">Книги</th><th scope="col">Участники</th><th scope="col">Лайки</th><th scope="col">Проекты</th></tr></thead><tbody>"#);
        for team in teams {
            write!(
                html,
                r#"<tr data-directory-team="{}"><td>{}</td><td><span class="team-directory__mobile-label">Книги: </span>{}</td><td><span class="team-directory__mobile-label">Участники: </span>{}</td><td><span class="team-directory__mobile-label">Лайки: </span>{}</td><td>{}</td></tr>"#,
                team.id, identity(team, media), team.public_books, team.public_members,
                team.public_likes, previews(team, covers)
            )
            .expect("String");
        }
        html.push_str("</tbody></table>");
    } else {
        html.push_str(r#"<div class="team-directory__grid" data-team-directory-view="grid">"#);
        for team in teams {
            write!(
                html,
                r#"<article class="team-directory__card" data-directory-team="{}">{}
<dl class="team-storefront__stats"><div><dt>Книги</dt><dd>{}</dd></div><div><dt>Участники</dt><dd>{}</dd></div><div><dt>Лайки</dt><dd>{}</dd></div></dl>{}</article>"#,
                team.id, identity(team, media), team.public_books, team.public_members,
                team.public_likes, previews(team, covers)
            )
            .expect("String");
        }
        html.push_str("</div>");
    }
    write!(
        html,
        r#"<form method="get" action="/teams" class="team-storefront__pager" aria-label="Страницы команд"><input type="hidden" name="search" value="{search}"><input type="hidden" name="sort" value="{sort}"><input type="hidden" name="view" value="{view}"><p>Страница {current}</p>"#
    )
    .expect("String");
    if current > 1 {
        write!(
            html,
            r#"<button class="ui-button ui-button--ghost" name="page" value="{}" type="submit">Назад</button>"#,
            current - 1
        )
        .expect("String");
    }
    if more {
        write!(
            html,
            r#"<button class="ui-button ui-button--ghost" name="page" value="{}" type="submit">Дальше</button>"#,
            current + 1
        )
        .expect("String");
    }
    html.push_str("</form></div></section>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_modes_escape_names_and_keep_separate_book_links() {
        let team = TeamDirectoryEntry {
            id: 8,
            slug: "ink".into(),
            name: "<team>".into(),
            description: "<script>".into(),
            public_books: 9,
            public_likes: 3,
            public_members: 1,
            has_cover: true,
            can_apply: true,
            pending_application: false,
            previews: vec![(42, "<book>".into())],
        };
        for view in ["grid", "table"] {
            let html = render(
                std::slice::from_ref(&team),
                &HashSet::from([42]),
                true,
                Options {
                    search: "\"<",
                    sort: TeamDirectorySort::Daily,
                    view,
                    page: 1,
                },
                true,
            );
            assert!(html.contains(&format!("data-team-directory-view=\"{view}\"")));
            assert!(html.contains("&lt;team&gt;"));
            assert!(html.contains("&lt;book&gt;"));
            assert!(html.contains("&quot;&lt;"));
            assert!(html.contains("/teams/ink#team-recruitment"));
            assert!(html.contains("Вступить в команду"));
            assert!(html.contains("/covers/teams/8/cover.webp"));
            assert!(html.contains("/covers/42/card.webp"));
            assert!(html.contains("href=\"/books/42\""));
            assert!(html.contains("href=\"/me/teams\""));
            assert!(html.contains("name=\"page\" value=\"2\""));
            assert!(!html.contains("<script>"));
            assert!(!html.contains("/me/teams/"));
        }
    }
}
