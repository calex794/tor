//! Public source-profile entry for direct mail and friendship; account lookup stays in tor-accounts.
use super::{deny, session_user, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use std::{collections::HashSet, fmt::Write as _, time::Duration};
use tor_accounts::services::security::session_token_digest;
use tor_books::repositories::{
    cover_slots::PgCoverSlots,
    translation_team_publication::{PgTeamPublication, PublicTeamCard},
};
use tor_commerce::repositories::{
    layer_feedback::PgLayerFeedback,
    layer_storefront::{self, ProfilePackageCard},
};
use tor_search::repositories::PgSearch;
use tor_social::repositories::book_collections::{PgBookCollections, ProfileCollectionCard};

pub(super) async fn page(
    State(state): State<AuthState>,
    Path(display_name): Path<String>,
    headers: HeaderMap,
) -> Response {
    let normalized = display_name.trim();
    if normalized.is_empty() || normalized.chars().count() > 80 {
        return deny(StatusCode::NOT_FOUND);
    }
    let (recipient, name) = match state
        .accounts
        .public_profile_by_display_name(normalized)
        .await
    {
        Ok(Some(row)) => row,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    render_profile(state, headers, recipient, name, None).await
}

pub(super) async fn by_handle(
    State(state): State<AuthState>,
    Path(handle): Path<String>,
    headers: HeaderMap,
) -> Response {
    let (recipient, name, canonical_handle) =
        match state.accounts.public_profile_by_handle(&handle).await {
            Ok(Some(row)) => row,
            Ok(None) => return deny(StatusCode::NOT_FOUND),
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        };
    render_profile(state, headers, recipient, name, Some(canonical_handle)).await
}

async fn render_profile(
    state: AuthState,
    headers: HeaderMap,
    recipient: i64,
    name: String,
    handle: Option<String>,
) -> Response {
    let visitor = match session_user(&state, &headers).await {
        Ok(value) => value,
        Err(status) => return deny(status),
    };
    let mut action = String::new();
    let mut cookies = Vec::new();
    if let Some(actor) = visitor.filter(|id| *id != recipient) {
        use tor_social::repositories::friendships::{FriendState, PgFriendships};
        let state_view = match PgFriendships::new(state.accounts.pool().clone())
            .state(actor, recipient)
            .await
        {
            Ok(value) => value,
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        };
        let (token, issued_cookies) = state.cookies.csrf_for_page(&headers);
        cookies = issued_cookies;
        let token = pages::escape_html(&token);
        let following = match state.creator_follows.is_following(actor, recipient).await {
            Ok(value) => value,
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        };
        let (suffix, label) = if following {
            ("unsubscribe", "Отписаться")
        } else {
            ("subscribe", "Подписаться")
        };
        // This action targets the active account, independently of Book discovery
        // and without conferring a chapter purchase or age entitlement.
        write!(
            action,
            "<form method=\"post\" action=\"/users/{recipient}/{suffix}\"><input type=\"hidden\" name=\"csrf_token\" value=\"{token}\"><button class=\"ui-button ui-button--ghost\" type=\"submit\">{label}</button></form>"
        )
        .expect("String");
        // The source shows mail on logged-in, non-self profiles.
        // The server's block/send guard remains authoritative after a click.
        write!(
            action,
            "<form method=\"post\" action=\"/mail/start/{recipient}\"><input type=\"hidden\" name=\"csrf_token\" value=\"{token}\"><button type=\"submit\" class=\"ui-button ui-button--ghost\">Почта</button></form>"
        )
        .expect("String");
        let friend_action = match state_view {
            FriendState::None => Some(("friend", "Добавить в друзья")),
            FriendState::Incoming => Some(("friend", "Принять в друзья")),
            FriendState::Friends => Some(("unfriend", "Удалить из друзей")),
            FriendState::Outgoing => Some(("unfriend", "Отменить заявку")),
            _ => None,
        };
        if let Some((suffix, label)) = friend_action {
            write!(
                action,
                "<form method=\"post\" action=\"/users/{recipient}/{suffix}\"><input type=\"hidden\" name=\"csrf_token\" value=\"{token}\"><button class=\"ui-button ui-button--ghost\" type=\"submit\">{label}</button></form>"
            )
            .expect("String");
        } else {
            action.push_str("<p>Действие недоступно: переписка заблокирована.</p>");
        }
        if state_view == FriendState::Outgoing {
            action.push_str("<p>Заявка уже отправлена.</p>");
        }
        if state_view == FriendState::Incoming {
            write!(
                action,
                "<form method=\"post\" action=\"/users/{recipient}/unfriend\"><input type=\"hidden\" name=\"csrf_token\" value=\"{token}\"><button class=\"ui-button ui-button--ghost\" type=\"submit\">Отклонить заявку</button></form>"
            )
            .expect("String");
        }
        if !matches!(
            state_view,
            FriendState::BlockedByMe | FriendState::BlockedMe
        ) {
            write!(
                action,
                "<form method=\"post\" action=\"/users/{recipient}/block\"><input type=\"hidden\" name=\"csrf_token\" value=\"{token}\"><button class=\"ui-button ui-button--ghost\" type=\"submit\">Заблокировать</button></form>"
            )
            .expect("String");
        }
    }
    let handle_label = handle.as_deref().map_or_else(String::new, |handle| {
        format!("<p>@{}</p>", pages::escape_html(handle))
    });
    let digest = state
        .cookies
        .session_token(&headers)
        .map(|token| session_token_digest(&token));
    let search = PgSearch::new(state.accounts.pool().clone()).with_session_digest(digest);
    let collections = PgBookCollections::new(state.accounts.pool().clone());
    let team_publication = PgTeamPublication::new(state.accounts.pool().clone());
    let (books, collections, mut packages, teams) = tokio::join!(
        tokio::time::timeout(
            Duration::from_secs(1),
            search.public_creator_books(recipient)
        ),
        tokio::time::timeout(
            Duration::from_secs(1),
            collections.public_profile_cards(recipient, digest.as_ref())
        ),
        profile_packages(&state, recipient),
        tokio::time::timeout(
            Duration::from_secs(1),
            team_publication.public_profile_cards(recipient, digest.as_ref())
        ),
    );
    let teams = teams.ok().and_then(Result::ok).unwrap_or_default();
    let books = books.ok().and_then(Result::ok);
    let collections = collections.ok().and_then(Result::ok);
    // One bounded cover batch for all three shelves (24 + 24 + 24).
    let mut ids: Vec<u64> = books
        .iter()
        .flatten()
        .map(|(id, _)| *id)
        .chain(
            collections
                .iter()
                .flatten()
                .flat_map(|row| row.book_ids.iter().copied()),
        )
        .chain(
            packages
                .iter()
                .flatten()
                .flat_map(|row| row.book_ids.iter().copied()),
        )
        .filter_map(|id| u64::try_from(id).ok())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let covers = PgCoverSlots::new(state.accounts.pool().clone());
    let feedback = PgLayerFeedback::new(state.accounts.pool().clone());
    let package_ids = packages
        .iter()
        .flatten()
        .map(|row| row.id)
        .collect::<Vec<_>>();
    let (covers, ratings) = tokio::join!(
        tokio::time::timeout(Duration::from_millis(150), covers.public_card_ids(&ids)),
        tokio::time::timeout(
            Duration::from_millis(150),
            feedback.public_basic_summaries(&package_ids)
        ),
    );
    let covers = covers.ok().and_then(Result::ok).unwrap_or_default();
    if let (Some(packages), Ok(Ok(ratings))) = (packages.as_mut(), ratings) {
        for row in packages {
            row.rating = ratings.get(&row.id).copied();
        }
    }
    let content = profile_content(
        &name,
        &handle_label,
        &action,
        books.as_deref(),
        &covers,
        collections.as_deref(),
        packages.as_deref(),
    )
    .replacen("<!--PUBLIC_PROFILE_TEAMS-->", &public_team_cards(&teams), 1);
    let html = pages::layout("Публичный профиль", "Профиль участника.", &content);
    // Name/handle come from the public account lookup, not viewer-specific shelves.
    let html = pages::seo_head::attach_preview(
        html,
        &pages::seo_head::profile_head(&name, handle.as_deref()),
    );
    private_response(html, &cookies)
}

async fn profile_packages(state: &AuthState, recipient: i64) -> Option<Vec<ProfilePackageCard>> {
    if !state.layer_pages_enabled {
        return None;
    }
    tokio::time::timeout(
        Duration::from_secs(1),
        layer_storefront::public_creator_package_cards(state.accounts.pool(), recipient),
    )
    .await
    .ok()
    .and_then(Result::ok)
}

fn profile_content(
    name: &str,
    handle_label: &str,
    action: &str,
    books: Option<&[(i64, String)]>,
    covers: &HashSet<u64>,
    collections: Option<&[ProfileCollectionCard]>,
    packages: Option<&[ProfilePackageCard]>,
) -> String {
    let avatar = pages::escape_html(&name.chars().next().unwrap_or('?').to_string());
    let name = pages::escape_html(name);
    let mut html = format!(
        r#"<section class="section tor-public-surface tor-profile"><div class="container">
        <header class="tor-public-hero tor-profile-hero">
        <div class="tor-profile-avatar" aria-hidden="true">{avatar}</div>
        <div class="tor-public-heading"><p class="tor-public-kicker">Публичный профиль</p>
        <h1>{name}</h1>{handle_label}</div>
        <div class="tor-profile-actions">{action}</div></header>
        <section class="tor-public-panel" aria-labelledby="profile-books">
        <h2 id="profile-books">Книги переводчика</h2><div class="tor-public-books">"#
    );
    match books {
        None => html.push_str(r#"<p class="ui-empty-state__text tor-profile-empty">Список книг временно недоступен.</p>"#),
        Some([]) => html.push_str(r#"<p class="ui-empty-state__text tor-profile-empty">Публичных книг пока нет.</p>"#),
        Some(books) => {
            for (id, title) in books {
                let title = pages::escape_html(title);
                let cover = pages::book_card_parts::mini_cover(
                    *id,
                    u64::try_from(*id).is_ok_and(|id| covers.contains(&id)),
                );
                write!(
                    html,
                    r#"<article class="tor-public-book"><a class="tor-public-book__link" href="/books/{id}">{cover}<span class="tor-public-book__title" title="{title}">{title}</span></a></article>"#
                )
                .expect("String");
            }
        }
    }
    html.push_str(
        r#"</div></section><section class="tor-public-panel" aria-labelledby="profile-collections">
        <h2 id="profile-collections">Коллекции</h2><div class="tor-collection-list">"#,
    );
    match collections {
        None => html.push_str(r#"<p class="ui-empty-state__text tor-profile-empty">Коллекции временно недоступны.</p>"#),
        Some([]) => html.push_str(r#"<p class="ui-empty-state__text tor-profile-empty">Публичных коллекций пока нет.</p>"#),
        Some(collections) => {
            for collection in collections {
                render_collection_card(&mut html, collection, covers);
            }
        }
    }
    html.push_str("</div></section>");
    if let Some(packages) = packages.filter(|rows| !rows.is_empty()) {
        html.push_str(
            r#"<section class="tor-public-panel" aria-labelledby="profile-packages">
            <h2 id="profile-packages">Пакеты книг</h2><div class="tor-collection-list">"#,
        );
        for package in packages {
            render_package_card(&mut html, package, covers);
        }
        html.push_str("</div></section>");
    }
    html.push_str("<!--PUBLIC_PROFILE_TEAMS--></div></section>");
    html
}

fn public_team_cards(teams: &[PublicTeamCard]) -> String {
    if teams.is_empty() {
        return String::new();
    }
    let mut html = String::from(
        r#"<section class="tor-public-panel" aria-labelledby="profile-teams"><h2 id="profile-teams">Команды и совместные проекты</h2><div class="tor-collection-list">"#,
    );
    for team in teams {
        write!(
            html,
            r#"<article class="tor-collection-tile" data-public-team="{}"><h3>{}</h3>"#,
            team.id,
            pages::escape_html(&team.name)
        )
        .expect("String");
        if !team.projects.is_empty() {
            html.push_str("<ul>");
            for (id, title) in &team.projects {
                write!(
                    html,
                    r#"<li data-public-team-project="{id}"><a href="/books/{id}">{}</a></li>"#,
                    pages::escape_html(title)
                )
                .expect("String");
            }
            html.push_str("</ul>");
        }
        html.push_str("</article>");
    }
    html.push_str("</div></section>");
    html
}

/// Representative miniatures are decorative, not official package covers.
fn profile_fan(ids: &[i64], covers: &HashSet<u64>) -> String {
    let mut html = String::new();
    for &id in ids.iter().take(2) {
        let cover = pages::book_card_parts::mini_cover(
            id,
            u64::try_from(id).is_ok_and(|id| covers.contains(&id)),
        );
        write!(
            html,
            r#"<span class="tor-profile-card__cover">{cover}</span>"#
        )
        .expect("String");
    }
    if html.is_empty() {
        html.push_str(r#"<span class="tor-profile-card__empty-cover">Книги</span>"#);
    }
    format!(r#"<div class="tor-profile-card__fan" aria-hidden="true">{html}</div>"#)
}

fn render_collection_card(html: &mut String, row: &ProfileCollectionCard, covers: &HashSet<u64>) {
    let fan = profile_fan(&row.book_ids, covers);
    let title = pages::escape_html(&row.title);
    let rating = if let Some(average) = row.average_rating.filter(|_| row.rating_count > 0) {
        format!(
            r#"<span class="tor-public-rating" aria-label="Оценка коллекции {average:.1} из 5" title="Оценок: {}">★ {average:.1}</span>"#,
            row.rating_count
        )
    } else {
        String::new()
    };
    write!(
        html,
        r#"<article class="tor-collection-tile tor-profile-card" data-profile-collection="{}">{fan}<div class="tor-profile-card__copy"><h3><a href="/collections/{}">{title}</a></h3><div class="tor-public-meta-row"><span>Книг: {}</span>{rating}</div></div></article>"#,
        row.id, row.id, row.visible_books
    )
    .expect("String");
}

fn render_package_card(html: &mut String, row: &ProfilePackageCard, covers: &HashSet<u64>) {
    let fan = profile_fan(&row.book_ids, covers);
    let title = pages::escape_html(&row.title);
    let price = crate::pc_amount::amount(row.price_minor);
    let term = if row.term_kind == "lifetime" {
        "Бессрочно"
    } else {
        "30 дней"
    };
    let rating = row
        .rating
        .filter(|value| value.count > 0 && (1.0..=5.0).contains(&value.average))
        .map_or_else(String::new, |value| {
            let average = value.average;
            format!(
                r#"<span class="tor-public-rating" aria-label="Оценка пакета {average:.2} из 5" title="Оценок: {}">★ {average:.2}</span>"#,
                value.count
            )
        });
    write!(
        html,
        r#"<article class="tor-collection-tile tor-profile-card" data-profile-package="{}">{fan}<div class="tor-profile-card__copy"><h3><a href="/layers/{}">{title}</a></h3><div class="tor-public-meta-row"><span>Книг без пометки: {}</span>{rating}<strong>{price} PC</strong><span>{term}</span></div></div></article>"#,
        row.id, row.id, row.basic_book_count
    )
    .expect("String");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_profile_escapes_identity_and_distinguishes_unavailable_from_empty() {
        let books = vec![(7, "<script>".to_owned())];
        let packages = vec![ProfilePackageCard {
            id: 3,
            title: "Пакет <b>".to_owned(),
            price_minor: 125,
            term_kind: "lifetime".to_owned(),
            basic_book_count: 2,
            book_ids: vec![7, 8],
            rating: None,
        }];
        let html = profile_content(
            "A&B",
            "",
            "",
            Some(&books),
            &HashSet::new(),
            None,
            Some(&packages),
        );
        assert!(html.contains("A&amp;B"));
        assert!(html.contains("&lt;script&gt;"));
        assert!(html.contains(r#"href="/books/7""#));
        assert!(html.contains("Коллекции временно недоступны"));
        assert!(!html.contains("<script>"));
        assert!(!html.contains("/covers/7/card.webp"));
        assert!(html.contains("Пакет &lt;b&gt;"));
        assert!(html.contains(r#"href="/layers/3""#));
        assert!(html.contains("Книг без пометки: 2"));
        assert!(html.contains("1,25 PC"));
        assert!(html.contains("Бессрочно"));
        assert!(!html.contains("★"));
        let mut package = packages[0].clone();
        package.rating = Some(tor_commerce::domain::layer_feedback::LayerRatingSummary {
            count: 2,
            average: 3.5,
        });
        let mut rated = String::new();
        render_package_card(&mut rated, &package, &HashSet::new());
        assert!(rated.contains("Оценка пакета 3.50 из 5"));
        assert!(rated.contains("Оценок: 2"));
        let empty = profile_content("A", "", "", Some(&[]), &HashSet::new(), Some(&[]), None);
        assert!(!empty.contains("profile-packages"));
        assert!(empty.contains("Публичных книг пока нет"));
        assert!(empty.contains("Публичных коллекций пока нет"));
        assert_eq!(empty.matches("tor-profile-empty").count(), 2);
        assert!(!empty.contains(r#"class="ui-empty-state""#));
    }

    #[test]
    fn named_team_projects_are_escaped_public_links_only() {
        let html = public_team_cards(&[PublicTeamCard {
            id: 8,
            name: "Team <script>".into(),
            projects: vec![(7, "Book <b>".into())],
        }]);
        assert!(html.contains("Team &lt;script&gt;"));
        assert!(html.contains("Book &lt;b&gt;"));
        assert!(html.contains(r#"href="/books/7""#));
        assert!(!html.contains("<script>"));
        assert!(!html.contains("/me/teams/"));
        assert!(public_team_cards(&[]).is_empty());
    }

    #[test]
    fn collection_card_uses_only_confirmed_covers_and_real_rating() {
        let mut row = ProfileCollectionCard {
            id: 11,
            title: "Сборник <script>".into(),
            visible_books: 3,
            book_ids: vec![7, 8],
            rating_count: 2,
            average_rating: Some(4.5),
        };
        let mut html = String::new();
        render_collection_card(&mut html, &row, &HashSet::from([7]));
        assert!(html.contains("Книг: 3"));
        assert!(html.contains("★ 4.5"));
        assert!(html.contains("Сборник &lt;script&gt;"));
        assert!(html.contains("/covers/7/card.webp"));
        assert!(!html.contains("/covers/8/card.webp"));
        assert!(!html.contains("<script>"));
        row.rating_count = 0;
        row.average_rating = None;
        html.clear();
        render_collection_card(&mut html, &row, &HashSet::new());
        assert!(!html.contains("★"));
        assert!(!html.contains("<img"));
    }
}
