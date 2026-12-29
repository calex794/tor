//! Shared account workspace; feature pages supply only their own content.
/// Shared, accessible account navigation for the overview and notification pages.
pub fn account_navigation(active: &str, _csrf: &str) -> String {
    // Logout belongs to the signed-in global header, not section navigation.
    let mut navigation = include_str!("../../../templates/account_nav.html").to_owned();
    // The creation page itself is only rendered after a verified grant.
    if active != "/me/books/new" && !crate::header_nav::can_create_books() {
        navigation = navigation.replace(
            r#"<a class="dashboard-nav__item" href="/me/books/new">Создать книгу</a>"#,
            "",
        );
    }
    let (target, current, title) = match active {
        "/me" => (active, "page", "Обзор"),
        "/me/library" => (active, "page", "Библиотека"),
        "/collections" => (active, "page", "Подборки"),
        path if path.starts_with("/collections/") => ("/collections", "location", "Подборки"),
        "/notifications" => (active, "page", "Уведомления"),
        "/mail" => (active, "page", "Личная почта"),
        "/mail/groups" => (active, "page", "Группы"),
        path if path.starts_with("/mail/group") => ("/mail/groups", "location", "Группы"),
        path if path.starts_with("/mail/") => ("/mail", "location", "Личная почта"),
        "/me/inbox" => (active, "page", "Обсуждения"),
        "/me/books" => (active, "page", "Мои книги"),
        "/me/books/new" => (active, "page", "Создать книгу"),
        "/me/stats/continuations" => (active, "page", "Статистика"),
        path if path.starts_with("/me/books/") => ("/me/books", "location", "Мои книги"),
        "/me/layers" => ("/me/books", "location", "Мои книги"),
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
    // Expand only the group owning the active destination, including without JS.
    if let Some(index) = navigation.find(&selected) {
        let marker = r#"<details class="account-nav-group">"#;
        if let Some(start) = navigation[..index].rfind(marker)
            && !navigation[start..index].contains("</details>")
        {
            navigation.insert_str(start + marker.len() - 1, " open");
        }
    }
    navigation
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
    fn personal_sections_share_one_navigation_and_never_contain_admin_links() {
        for (route, target) in [
            ("/collections", "/collections"),
            ("/collections/1", "/collections"),
            ("/mail", "/mail"),
            ("/mail/1", "/mail"),
            ("/mail/groups", "/mail/groups"),
            ("/mail/group-invitations", "/mail/groups"),
            ("/me/inbox", "/me/inbox"),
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
        }
        assert!(account_navigation("/me/rankings", "")
            .contains(r#"<details class="account-nav-group" open>"#));
    }
}
