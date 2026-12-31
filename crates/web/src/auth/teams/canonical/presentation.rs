//! TEAM-04B: native server-rendered Team storefront; no new ACL or write path.
use super::artwork::Artwork;
use crate::pages::{book_card_parts::mini_cover, escape_html};
use std::{collections::HashSet, fmt::Write};
use tor_books::repositories::{
    translation_team_publication::{PublicTeamMember, TeamBookSort, TeamStorefront},
    translation_teams::VisibleTeamAddress,
};

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum StorefrontTab {
    Books,
    Members,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum BookMode {
    Auto,
    Grid,
    Covers,
    List,
}

impl BookMode {
    fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Grid => "grid",
            Self::Covers => "covers",
            Self::List => "list",
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct ViewOptions<'a> {
    pub tab: StorefrontTab,
    pub mode: BookMode,
    pub search: &'a str,
    pub sort: TeamBookSort,
    pub current_page: i64,
    pub after: i64,
    pub page_size: i64,
}

#[derive(Default)]
pub(super) struct TeamPanels<'a> {
    pub members: Option<&'a str>,
    pub recruitment: &'a str,
}

pub(super) fn render(
    address: &VisibleTeamAddress,
    public: Option<&TeamStorefront>,
    covers: &HashSet<u64>,
    members: &[PublicTeamMember],
    artwork: &Artwork,
    panels: TeamPanels<'_>,
    options: ViewOptions<'_>,
) -> String {
    let slug = escape_html(&address.canonical_slug);
    let name = public.map_or(address.name.as_str(), |view| view.name.as_str());
    let description = public.map_or(address.description.as_str(), |view| {
        view.description.as_str()
    });
    let mut html = String::from(
        r#"<section class="tor-public-page team-storefront"><div class="container">
<nav class="team-storefront__tabs" aria-label="Разделы команды">"#,
    );
    for (tab, query, label) in [
        (StorefrontTab::Books, "", "Книги"),
        (StorefrontTab::Members, "?tab=members", "Участники"),
    ] {
        let current = if tab == options.tab {
            r#" aria-current="page""#
        } else {
            ""
        };
        write!(
            html,
            r#"<a href="/teams/{slug}{query}"{current}>{label}</a>"#
        )
        .expect("String");
    }
    // The global directory is introduced separately; do not emit a dead link.
    html.push_str("</nav>");
    write!(
        html,
        r#"<header class="team-storefront__header">
<h1>{}</h1>
<div class="team-storefront__hero">
{}
<div class="team-storefront__about">
{}
<p class="team-storefront__description">{}</p>"#,
        escape_html(name),
        artwork.cover(address.team_id),
        artwork.banner(address.team_id),
        escape_html(description)
    )
    .expect("String");
    if let Some(view) = public {
        write!(
            html,
            r#"<dl class="team-storefront__stats">
<div><dt>Участники</dt><dd data-team-count="members">{}</dd></div>
<div><dt>Книги</dt><dd data-team-count="books">{}</dd></div>
<div><dt>Лайки</dt><dd data-team-count="likes">{}</dd></div></dl>"#,
            view.public_members, view.public_books, view.public_likes
        )
        .expect("String");
    }
    html.push_str("</div></div>");
    if address.can_manage {
        write!(
            html,
            r#"<div class="team-storefront__actions"><a class="ui-button ui-button--ghost" href="/me/teams/{}">Управление командой</a><a class="ui-button" href="/me/teams/{}/books">Управление книгами</a><a class="ui-button" href="/teams/{slug}?pick=true">Выбрать свои книги</a>"#,
            address.team_id, address.team_id
        )
        .expect("String");
        if address.is_owner {
            write!(
                html,
                r#"<a class="ui-button ui-button--ghost" href="/me/teams/{}/analytics">Статистика команды</a>"#,
                address.team_id
            )
            .expect("String");
        }
        html.push_str("</div>");
    }
    html.push_str(panels.recruitment);
    html.push_str(
        r#"</header><section class="tor-public-panel" aria-label="Команда" data-team-storefront>"#,
    );
    if options.tab == StorefrontTab::Members
        && address.is_owner
        && let Some(panel) = panels.members
    {
        html.push_str(panel);
    } else {
        if let Some(view) = public {
            match options.tab {
                StorefrontTab::Books => render_books(&mut html, &slug, view, covers, options),
                StorefrontTab::Members => render_members(&mut html, &slug, members, options),
            }
        } else {
            html.push_str("<p>Команда пока не опубликована. Этот предварительный просмотр доступен её участникам.</p>");
        }
        if options.tab == StorefrontTab::Members {
            html.push_str(panels.members.unwrap_or_default());
        }
    }
    html.push_str("</section></div></section>");
    html
}

fn sort_key(sort: TeamBookSort) -> &'static str {
    match sort {
        TeamBookSort::Recent => "recent",
        TeamBookSort::Likes => "likes",
        TeamBookSort::Title => "title",
    }
}

fn render_books(
    html: &mut String,
    slug: &str,
    view: &TeamStorefront,
    covers: &HashSet<u64>,
    options: ViewOptions<'_>,
) {
    let mode = options.mode.key();
    let search = escape_html(options.search);
    let sort = sort_key(options.sort);
    write!(
        html,
        r#"<h2>Книги команды</h2><form method="get" action="/teams/{slug}" class="team-storefront__filters">
<label>Поиск по названию или ID<input class="ui-input" name="search" maxlength="200" value="{search}"></label>
<label>Сортировка<select class="ui-select" name="sort">"#
    )
    .expect("String");
    for (value, label) in [
        ("recent", "Новые"),
        ("title", "Название"),
        ("likes", "Лайки"),
    ] {
        let selected = if value == sort { " selected" } else { "" };
        write!(
            html,
            r#"<option value="{value}"{selected}>{label}</option>"#
        )
        .expect("String");
    }
    html.push_str(r#"</select></label><label>Вид<select class="ui-select" name="view">"#);
    for (value, label) in [
        ("auto", "По умолчанию"),
        ("grid", "Плитка"),
        ("covers", "Обложки"),
        ("list", "Список"),
    ] {
        let selected = if value == mode { " selected" } else { "" };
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
        html.push_str(
            r#"<div class="ui-empty-state"><p>Нет доступных книг по этому запросу.</p></div>"#,
        );
    } else {
        write!(
            html,
            r#"<div class="catalog-v5"><div class="catalog-v5__results" data-catalog-view="{mode}"><div class="catalog-grid">"#
        )
        .expect("String");
        for book in &view.books {
            let Ok(id) = u64::try_from(book.id) else {
                continue;
            };
            let title = escape_html(&book.title);
            let cover = mini_cover(id, covers.contains(&id));
            write!(
                html,
                r#"<article class="book-mini-card book-mini-card--compact"><a class="book-mini-card__link" href="/books/{id}" aria-label="{title}">{cover}<div class="book-mini-card__body"><h3 class="book-mini-card__title" title="{title}">{title}</h3><div class="book-mini-card__meta">Лайки: {}</div></div></a></article>"#,
                book.likes
            )
            .expect("String");
        }
        html.push_str("</div></div></div>");
    }
    let total_pages =
        (view.matching_books.saturating_add(options.page_size - 1) / options.page_size).max(1);
    let current = options.current_page;
    write!(
        html,
        r#"<form method="get" action="/teams/{slug}" class="team-storefront__pager" aria-label="Страницы книг">
<input type="hidden" name="search" value="{search}"><input type="hidden" name="sort" value="{sort}"><input type="hidden" name="view" value="{mode}">
<p>Страница {current} из {total_pages}</p>"#
    )
    .expect("String");
    if current > 1 {
        write!(
            html,
            r#"<button class="ui-button ui-button--ghost" name="page" value="{}" type="submit">Назад</button>"#,
            current.saturating_sub(1).min(total_pages)
        )
        .expect("String");
    }
    if current < total_pages {
        write!(
            html,
            r#"<button class="ui-button ui-button--ghost" name="page" value="{}" type="submit">Дальше</button>"#,
            current + 1
        )
        .expect("String");
    }
    html.push_str("</form>");
}

fn render_members(
    html: &mut String,
    slug: &str,
    members: &[PublicTeamMember],
    options: ViewOptions<'_>,
) {
    html.push_str("<h2>Участники команды</h2>");
    let limit = options.page_size as usize;
    if members.is_empty() {
        html.push_str(r#"<div class="ui-empty-state"><p>Нет публичных участников на этой странице.</p></div>"#);
    } else {
        html.push_str(r#"<ul class="team-storefront__members">"#);
        for member in members.iter().take(limit) {
            let role = if member.is_owner {
                "Владелец"
            } else {
                "Участник"
            };
            write!(
                html,
                r#"<li data-team-member="{}"><span>{}</span><small>{role}</small></li>"#,
                member.user_id,
                escape_html(&member.display_name)
            )
            .expect("String");
        }
        html.push_str("</ul>");
    }
    html.push_str(r#"<nav class="team-storefront__pager" aria-label="Страницы участников">"#);
    if options.after > 0 {
        write!(
            html,
            r#"<a class="ui-button ui-button--ghost" href="/teams/{slug}?tab=members">К началу</a>"#
        )
        .expect("String");
    }
    if members.len() > limit
        && let Some(last) = members.get(limit - 1)
    {
        write!(
            html,
            r#"<a class="ui-button ui-button--ghost" href="/teams/{slug}?tab=members&amp;after={}">Дальше</a>"#,
            last.user_id
        )
        .expect("String");
    }
    html.push_str("</nav>");
}

#[cfg(test)]
mod tests {
    use super::*;
    use tor_books::repositories::translation_team_publication::PublicTeamBook;

    #[test]
    fn public_page_escapes_metadata_reuses_covers_and_keeps_management_private() {
        let address = VisibleTeamAddress {
            team_id: 3,
            canonical_slug: "ink".into(),
            name: "<script>".into(),
            description: "<img>".into(),
            published: true,
            can_manage: false,
            is_owner: false,
        };
        let view = TeamStorefront {
            team_id: 3,
            name: address.name.clone(),
            description: address.description.clone(),
            public_members: 1,
            public_books: 2,
            public_likes: 3,
            matching_books: 2,
            books: vec![PublicTeamBook {
                id: 8,
                title: "<book>".into(),
                likes: 3,
            }],
        };
        let options = ViewOptions {
            tab: StorefrontTab::Books,
            mode: BookMode::List,
            search: "\"<",
            sort: TeamBookSort::Likes,
            current_page: 1,
            after: 0,
            page_size: 1,
        };
        let html = render(
            &address,
            Some(&view),
            &HashSet::from([8]),
            &[],
            &Artwork::default(),
            TeamPanels::default(),
            options,
        );
        assert!(html.contains("&lt;script&gt;"));
        assert!(html.contains("&lt;book&gt;"));
        assert!(html.contains("&quot;&lt;"));
        assert!(html.contains("/covers/8/card.webp"));
        assert!(html.contains(r#"data-catalog-view="list""#));
        assert!(html.contains(r#"name="page" value="2""#));
        assert!(!html.contains("/me/teams/"));
        assert!(!html.contains("<script>"));
        let roster = [PublicTeamMember {
            user_id: 7,
            display_name: "<member>".into(),
            is_owner: false,
        }];
        let html = render(
            &address,
            Some(&view),
            &HashSet::new(),
            &roster,
            &Artwork::default(),
            TeamPanels::default(),
            ViewOptions {
                tab: StorefrontTab::Members,
                ..options
            },
        );
        assert!(html.contains("&lt;member&gt;"));
        assert!(!html.contains("/covers/"));
    }
}
