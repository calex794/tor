//! E-05: private, keyset-paged followed creators. No public follower listing.
use super::{account::private_account_layout, account_navigation, escape_html};
use axum::response::Html;
use std::fmt::Write as _;
use tor_social::services::follow::{CreatorLoyaltyState, ManagedCreator};

/// All routes and classes are server-generated; csrf is escaped by the caller.
pub fn creator_follow_control(
    action: &str,
    escaped_csrf: &str,
    label: &str,
    class: &str,
    loyalty: Option<CreatorLoyaltyState>,
    return_to_creators: bool,
) -> String {
    let (label, restore) = match loyalty {
        Some(state) if !state.active => ("Восстановить подписку", Some(state)),
        _ => (label, None),
    };
    let mut html = format!(
        r#"<form method="post" action="{action}" class="{class}"><input type="hidden" name="csrf_token" value="{escaped_csrf}">"#
    );
    if let Some(state) = restore {
        write!(
            html,
            r#"<input type="hidden" name="restore_period_id" value="{}">"#,
            state.period_id
        )
        .expect("String");
    }
    if return_to_creators {
        html.push_str(r#"<input type="hidden" name="return_to_creators" value="1">"#);
    }
    write!(
        html,
        r#"<button class="ui-button ui-button--ghost" type="submit">{label}</button>"#
    )
    .expect("String");
    if let Some(remaining) = restore.and_then(|state| state.restore_seconds_remaining) {
        write!(
            html,
            r#"<p class="creator-follow-date" data-creator-restore-remaining="{remaining}">До потери стажа: {} ч {} мин {} с</p>"#,
            remaining / 3600,
            remaining % 3600 / 60,
            remaining % 60
        )
        .expect("String");
    }
    html.push_str("</form>");
    html
}

pub fn creator_unfollow_confirmation(
    action: &str,
    destination: &str,
    csrf: &str,
    loyalty: CreatorLoyaltyState,
) -> Html<String> {
    let csrf = escape_html(csrf);
    let days = loyalty.active_seconds / 86400;
    let hours = loyalty.active_seconds % 86400 / 3600;
    let content = format!(
        r#"<section class="section"><div class="container"><section class="book-section-card" aria-labelledby="creator-unfollow-title">
        <h1 id="creator-unfollow-title">Отписаться от переводчика?</h1>
        <p>Ваш стаж подписки: {days} дн. {hours} ч.</p>
        <p>Вы перестанете получать новые уведомления по этой подписке и пользоваться скидками подписчика. Купленные главы сохранятся.</p>
        <p>В течение 24 часов можно восстановить подписку без потери стажа. Время отписки не засчитывается.</p>
        <form method="post" action="{action}">
        <input type="hidden" name="csrf_token" value="{csrf}">
        <input type="hidden" name="confirmed_period_id" value="{}">
        <a class="ui-button ui-button--ghost" href="{destination}">Отмена</a>
        <button class="ui-button" type="submit">Отписаться</button>
        </form></section></div></section>"#,
        loyalty.period_id
    );
    private_account_layout("Подтверждение отписки", "Условия восстановления подписки.", &content)
}

pub fn creator_follows(
    creators: &[ManagedCreator],
    next: Option<i64>,
    csrf: &str,
) -> Html<String> {
    let mut cards = if creators.is_empty() {
        String::from(
            r#"<section class="book-section-card creator-follow-empty"><h2>Пока нет подписок</h2><p>Вы пока не подписаны на авторов. Откройте книгу и нажмите «Следить за автором».</p><a class="ui-button" href="/catalog">Перейти в каталог</a></section>"#,
        )
    } else {
        String::from(r#"<ul class="creator-follow-list">"#)
    };
    for row in creators {
        let creator = &row.creator;
        write!(
            cards,
            "<li class=\"book-section-card creator-follow-card\"><h2>{}</h2><p class=\"creator-follow-date\">Подписка с {} (UTC)</p>",
            escape_html(&creator.display_name),
            escape_html(&creator.started_day),
        )
        .expect("String");
        if let Some((book_id, title)) = &creator.source_book {
            write!(
                cards,
                "<p>Источник: <a class=\"text-link\" href=\"/books/{book_id}\">{}</a></p>",
                escape_html(title),
            )
            .expect("String");
        }
        let days = row.loyalty.active_seconds / 86400;
        write!(cards, "<p>Накопленный стаж: {days} дн.</p>").expect("String");
        let route = if row.loyalty.active {
            format!("/me/creators/{}/unfollow", creator.creator_user_id)
        } else {
            format!("/users/{}/subscribe", creator.creator_user_id)
        };
        cards.push_str(&creator_follow_control(
            &route,
            &escape_html(csrf),
            "Отписаться от автора",
            "",
            Some(row.loyalty),
            !row.loyalty.active,
        ));
        cards.push_str("</li>");
    }
    if !creators.is_empty() {
        cards.push_str("</ul>");
    }
    if let Some(cursor) = next {
        write!(
            cards,
            "<p><a class=\"text-link\" href=\"/me/creators?after={cursor}\">Следующая страница</a></p>"
        )
        .expect("String");
    }
    let content = format!(
        r#"<section class="me-page"><div class="container account-layout">{navigation}
           <div class="account-main creator-follow-workspace" role="region" aria-label="Подписки на авторов">
           {cards}
           </div></div></section>"#,
        navigation = account_navigation("/me/creators", csrf),
    );
    private_account_layout(
        "Подписки на авторов",
        "Ваши подписки на аккаунты авторов.",
        &content,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_creator_page_uses_account_navigation_and_catalog_link() {
        let page = creator_follows(&[], None, "csrf").0;
        assert!(page.contains(r#"href="/me/creators" aria-current="page""#));
        assert!(page.contains("creator-follow-empty"));
        assert!(page.contains(r#"role="region" aria-label="Подписки на авторов""#));
        assert!(!page.contains("creator-follow-workspace__heading"));
        assert!(!page.contains(">Подписки на авторов</h1>"));
        assert!(!page.contains(r#"class="ui-page-header__title">Подписки на авторов"#));
        assert!(page.contains(r#"href="/catalog">Перейти в каталог"#));
        assert!(!page.contains(r#"class="creator-follow-list""#));
    }

    #[test]
    fn e_05_follower_list_escapes_source_names_and_csrf() {
        let page = creator_follows(
            &[ManagedCreator {
                creator: tor_social::services::follow::FollowedCreator {
                    period_id: 2,
                    creator_user_id: 17,
                    display_name: "<script>Harmful".to_owned(),
                    started_day: "2026-10-31".to_owned(),
                    source_book: Some((28, "<img src=x>".to_owned())),
                },
                loyalty: CreatorLoyaltyState {
                    period_id: 2,
                    active: true,
                    active_seconds: 90 * 86400,
                    restore_seconds_remaining: None,
                    loyalty_root_period_id: 2,
                },
            }],
            Some(2),
            "csrf\"><script>",
        )
        .0;
        assert!(page.contains("&lt;script&gt;Harmful"));
        assert!(page.contains("&lt;img src=x&gt;"));
        assert!(page.contains("href=\"/books/28\""));
        assert!(page.contains("href=\"/me/creators?after=2\""));
        assert!(page.contains("action=\"/me/creators/17/unfollow\""));
        assert!(!page.contains("<script>Harmful"));
        assert!(!page.contains("value=\"csrf\"><script>"));
    }
}
