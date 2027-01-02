//! Shared account workspace; feature pages supply only their own content.
use crate::header_nav::AccountSections;

mod navigation_icons;

/// Shared, accessible account navigation for the overview and notification pages.
pub fn account_navigation(active: &str, _csrf: &str) -> String {
    account_navigation_for(
        active,
        crate::header_nav::can_manage_layers(),
        crate::header_nav::account_sections(),
    )
}

fn account_navigation_for(
    active: &str,
    can_manage_layers: bool,
    author: AccountSections,
) -> String {
    // Logout belongs to the signed-in global header, not section navigation.
    // Layer handlers independently authorize the route before rendering.
    let layer_page = active == "/me/layers" || active.starts_with("/me/layers/");
    let layer_link = if can_manage_layers || layer_page {
        r#"<a class="dashboard-nav__item" href="/me/layers">Мои пакеты книг</a>"#
    } else {
        ""
    };
    let team_page = active == "/me/teams" || active.starts_with("/me/teams/");
    let team_link = if author.has_books || author.show_teams || team_page {
        r#"<a class="dashboard-nav__item" href="/me/teams">Мои команды</a>"#
    } else {
        ""
    };
    let stats_link = if author.has_books {
        r#"<a class="dashboard-nav__item" href="/me/stats/continuations">Статистика</a>"#
    } else {
        ""
    };
    let finance_link = if author.has_income_history {
        r#"<a class="dashboard-nav__item" href="/me/finance">Финансы автора</a>"#
    } else {
        ""
    };
    let mut navigation = include_str!("../../../templates/account_nav.html")
        .replace("<!--LAYER_NAV_LINK-->", layer_link)
        .replace("<!--TEAM_NAV_LINK-->", team_link)
        .replace("<!--AUTHOR_STATS_NAV_LINK-->", stats_link)
        .replace("<!--AUTHOR_FINANCE_NAV_LINK-->", finance_link);
    navigation_icons::decorate(&mut navigation);
    decorate_unread(&mut navigation, "Уведомления", author.unread_notifications);
    decorate_unread(&mut navigation, "Обсуждения", author.unread_discussions);
    let (target, current, title) = match active {
        "/me" => (active, "page", "Обзор"),
        "/me/library" => (active, "page", "Библиотека"),
        "/collections" => (active, "page", "Подборки"),
        path if path.starts_with("/collections/") => ("/collections", "location", "Подборки"),
        "/notifications" => (active, "page", "Уведомления"),
        "/mail" => (active, "page", "Почта"),
        path if path.starts_with("/mail/") => ("/mail", "location", "Почта"),
        "/me/inbox" => (active, "page", "Обсуждения"),
        "/me/books" => (active, "page", "Мои книги"),
        "/me/stats/continuations" => (active, "page", "Статистика"),
        path if path.starts_with("/me/books/") => ("/me/books", "location", "Мои книги"),
        "/me/layers" => (active, "page", "Мои пакеты книг"),
        path if path.starts_with("/me/layers/") => ("/me/layers", "location", "Мои пакеты книг"),
        "/me/teams" => (active, "page", "Мои команды"),
        path if path.starts_with("/me/teams/") => ("/me/teams", "location", "Мои команды"),
        "/me/finance" => (active, "page", "Финансы автора"),
        "/me/creators" => (active, "page", "Подписки на авторов"),
        "/personal-books" => (active, "page", "Личные книги"),
        path if path.starts_with("/personal-books/") => {
            ("/personal-books", "location", "Личные книги")
        }
        "/me/rankings" => (active, "page", "Мой рейтинг"),
        "/me/referrals" => (active, "page", "Приглашения"),
        "/me/comment-appeals" => (active, "page", "Апелляции по комментариям"),
        "/me/free-comment-appeals" | "/me/paid-comment-appeals" => (
            "/me/comment-appeals",
            "location",
            "Апелляции по комментариям",
        ),
        "/me/settings" => (active, "page", "Настройки профиля"),
        "/me/notification-settings" => (active, "page", "Настройки уведомлений"),
        "/me/settings/password" => (active, "page", "Сменить пароль"),
        "/me/security/sessions" => (active, "page", "Устройства и сеансы"),
        "/me/recommendations" => (active, "page", "Рекомендации"),
        _ => return navigation.replace("<!--WORKSPACE_CURRENT-->", "Мои разделы"),
    };
    navigation = navigation.replace("<!--WORKSPACE_CURRENT-->", title);
    let needle = format!("class=\"dashboard-nav__item\" href=\"{target}\"");
    let selected = format!(
        "class=\"dashboard-nav__item is-active\" href=\"{target}\" aria-current=\"{current}\""
    );
    navigation = navigation.replacen(&needle, &selected, 1);
    // A flat navigation has no disclosure state to change on selection.
    navigation
}

/// Swap/refund links are inserted by the overview after the main menu render.
pub(super) fn optional_navigation_link(markup: &str) -> String {
    let mut link = markup.to_owned();
    navigation_icons::decorate(&mut link);
    link
}

fn decorate_unread(navigation: &mut String, label: &str, unread: Option<u16>) {
    let Some(count) = unread.filter(|&count| count > 0) else {
        return;
    };
    let count = if count >= 100 { "99+".to_owned() } else { count.to_string() };
    let before = format!(">{label}</a>");
    let after = format!(
        r#">{label}<span class="account-nav-unread" aria-label="Непрочитано: {count}">{count}</span></a>"#
    );
    *navigation = navigation.replacen(&before, &after, 1);
}

/// Shared outer grid, distinct from public pages and standalone readers.
pub fn account_workspace(active: &str, csrf: &str, classes: &str, body: &str) -> String {
    let navigation = account_navigation(active, csrf);
    let classes = if classes.is_empty() {
        "me-page".to_owned()
    } else {
        format!("me-page {classes}")
    };
    format!(
        r#"<section class="{classes}"><div class="container account-layout">{navigation}<div class="account-main">{body}</div></div></section>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_navigation_has_own_destination_and_live_capability() {
        for active in ["/me", "/me/books", "/me/library"] {
            assert!(!account_navigation_for(active, false, AccountSections::default()).contains("href=\"/me/layers\""));
            assert_eq!(
                account_navigation_for(active, true, AccountSections::default())
                    .matches("href=\"/me/layers\"")
                    .count(),
                1
            );
        }
        let index = account_navigation_for("/me/layers", true, AccountSections::default());
        assert!(index.contains(r#"href="/me/layers" aria-current="page""#));
        assert!(!index.contains(r#"href="/me/books" aria-current="#));
        let child = account_navigation_for("/me/layers/5/books", true, AccountSections::default());
        assert!(child.contains(r#"href="/me/layers" aria-current="location""#));
    }

    #[test]
    fn author_links_depend_on_books_and_actual_earning_history_independently() {
        for has_books in [false, true] {
            for has_income_history in [false, true] {
                let capabilities = AccountSections {
                    has_books,
                    has_income_history,
                    ..AccountSections::default()
                };
                let html = account_navigation_for("/me", false, capabilities);
                assert_eq!(
                    html.contains("href=\"/me/stats/continuations\""),
                    has_books
                );
                assert_eq!(html.contains("href=\"/me/finance\""), has_income_history);
                for always in ["/me/books", "/personal-books", "/me/library"] {
                    assert!(html.contains(&format!("href=\"{always}\"")));
                }
                let finance = account_navigation_for("/me/finance", false, capabilities);
                assert_eq!(
                    finance.contains(r#"href="/me/finance" aria-current="page""#),
                    has_income_history
                );
            }
        }
    }

    #[test]
    fn team_link_preserves_active_workspace_and_author_discovery() {
        let reader = AccountSections::default();
        assert!(!account_navigation_for("/me", false, reader).contains("href=\"/me/teams\""));
        for sections in [
            AccountSections {
                has_books: true,
                ..reader
            },
            AccountSections {
                show_teams: true,
                ..reader
            },
        ] {
            assert!(account_navigation_for("/me", false, sections).contains("href=\"/me/teams\""));
        }
        for (route, current) in [("/me/teams", "page"), ("/me/teams/42", "location")] {
            assert!(account_navigation_for(route, false, reader)
                .contains(&format!("href=\"/me/teams\" aria-current=\"{current}\"")));
        }
    }

    #[test]
    fn unread_badges_are_capped_and_missing_or_zero_is_not_rendered() {
        let sections = AccountSections {
            unread_notifications: Some(100),
            unread_discussions: Some(3),
            ..AccountSections::default()
        };
        let html = account_navigation_for("/notifications", false, sections);
        assert_eq!(html.matches("class=\"account-nav-unread\"").count(), 2);
        assert!(html.contains("Непрочитано: 99+"));
        assert!(html.contains("Непрочитано: 3"));
        for sections in [
            AccountSections::default(),
            AccountSections {
                unread_notifications: Some(0),
                unread_discussions: Some(0),
                ..AccountSections::default()
            },
        ] {
            assert!(!account_navigation_for("/me", false, sections).contains("account-nav-unread"));
        }
    }

    #[test]
    fn personal_sections_share_one_navigation_and_never_contain_admin_links() {
        for (route, target) in [
            ("/collections", "/collections"),
            ("/collections/1", "/collections"),
            ("/mail", "/mail"),
            ("/mail/1", "/mail"),
            ("/mail/groups", "/mail"),
            ("/mail/groups/1", "/mail"),
            ("/mail/group-invitations", "/mail"),
            ("/mail/group-transfers", "/mail"),
            ("/me/inbox", "/me/inbox"),
            ("/me/books", "/me/books"),
            ("/me/books/new", "/me/books"),
            ("/me/rankings", "/me/rankings"),
            ("/me/referrals", "/me/referrals"),
            ("/personal-books", "/personal-books"),
            ("/personal-books/1/edit", "/personal-books"),
            ("/me/free-comment-appeals", "/me/comment-appeals"),
            ("/me/paid-comment-appeals", "/me/comment-appeals"),
            ("/me/settings/password", "/me/settings/password"),
            ("/me/security/sessions", "/me/security/sessions"),
            ("/me/notification-settings", "/me/notification-settings"),
        ] {
            let html = account_workspace(route, "<csrf>", "", "<h1>Test</h1>");
            assert_eq!(html.matches("class=\"account-sidebar\"").count(), 1);
            assert_eq!(html.matches("class=\"account-main\"").count(), 1);
            assert_eq!(html.matches("aria-current=").count(), 1);
            assert!(html.contains(&format!("href=\"{target}\" aria-current=")));
            assert!(!html.contains("action=\"/logout\""));
            assert!(!html.contains("class=\"account-sidebar__logout\""));
            assert!(!html.contains("href=\"/odmen"));
            assert!(!html.contains("href=\"/me/books/new\""));
        }
        assert!(!account_navigation("/mail/groups", "").contains("href=\"/mail/groups\""));
        let flat = account_navigation("/me/rankings", "");
        assert_eq!(
            flat.matches("class=\"account-nav-icon\"").count(),
            flat.matches("<a class=\"dashboard-nav__item").count()
        );
        assert_eq!(
            flat.matches("aria-hidden=\"true\" focusable=\"false\"").count(),
            flat.matches("class=\"account-nav-icon\"").count()
        );
        assert!(!flat.contains("<details"));
        assert!(!flat.contains("<summary"));
        assert_eq!(flat.matches("class=\"dashboard-nav__group-label\"").count(), 2);
        assert!(flat.contains("aria-labelledby=\"account-author-nav-title\""));
        assert!(flat.contains("href=\"/me/rankings\" aria-current=\"page\""));
    }
}
