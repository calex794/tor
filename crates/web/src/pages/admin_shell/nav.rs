//! Shared admin route inventory and presentation; no authority or IO.
use super::AttentionCounts;
use std::fmt::Write as _;

pub(super) struct NavGroup {
    title: &'static str,
    icon: &'static str,
    pub(super) links: &'static [(&'static str, &'static str)],
}

pub(super) const GROUPS: &[NavGroup] = &[
    NavGroup {
        title: "Модерация",
        icon: "M12 22s8-4 8-11V5l-8-3-8 3v6c0 7 8 11 8 11Z M9 12l2 2 4-4",
        links: &[
            ("/moderation/books/registrations", "Регистрация книг"),
            ("/moderation/covers", "Обложки книг"),
            ("/moderation/books/deletions", "Удаление книг"),
            ("/moderation/books/control", "Контроль книг"),
            ("/moderation/layers/covers", "Обложки пакетов"),
            ("/moderation/teams/media", "Изображения команд"),
            ("/moderation/books/alerts", "Сигналы ожидания"),
            ("/moderation/books/reviews", "Журнал решений"),
        ],
    },
    NavGroup {
        title: "Жалобы и апелляции",
        icon: "M4 4h16v12H9l-5 5V4 M8 8h8 M8 12h5",
        links: &[
            ("/odmen/book-reports", "Жалобы на книги"),
            ("/odmen/book-comment-appeals", "Апелляции по книгам"),
            ("/odmen/free-comment-reports", "Жалобы: бесплатные главы"),
            ("/odmen/free-comment-appeals", "Апелляции: бесплатные главы"),
            ("/odmen/paid-comment-reports", "Жалобы: платные главы"),
            ("/odmen/paid-comment-appeals", "Апелляции: платные главы"),
            ("/odmen/recommendation-reports", "Жалобы на рекомендации"),
        ],
    },
    NavGroup {
        title: "Пользователи",
        icon: "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2 M9 3a4 4 0 1 0 0 8 4 4 0 0 0 0-8 M22 21v-2a4 4 0 0 0-3-3.87 M16 3.13a4 4 0 0 1 0 7.75",
        links: &[
            ("/odmen/support", "Поддержка"),
            ("/odmen/users", "Пользователи"),
            ("/odmen/mail", "Личные сообщения"),
            ("/odmen/security/sessions", "Сеансы пользователей"),
        ],
    },
    NavGroup {
        title: "Книги и финансы",
        icon: "M3 5h16a2 2 0 0 1 2 2v12H5a2 2 0 0 1-2-2V5Z M3 9h18 M15 14h2",
        links: &[
            ("/odmen/finance/refunds", "Возвраты"),
            ("/odmen/finance/payouts", "Заявки на резерв"),
        ],
    },
    NavGroup {
        title: "Продвижение",
        icon: "M3 17l6-6 4 4 8-8 M15 7h6v6",
        links: &[
            ("/odmen/recommendations", "Рекомендации"),
            ("/odmen/recommendations/manage", "Ручные связи книг"),
            ("/odmen/promotion/editorial", "Редакционное продвижение"),
            ("/odmen/promotion/home", "Настройки книжной витрины"),
            ("/odmen/surprises", "Сюрпризы"),
        ],
    },
    NavGroup {
        title: "Аналитика",
        icon: "M3 3v18h18 M8 16v-4 M13 16V8 M18 16V5",
        links: &[
            ("/odmen/audience", "Аудитория"),
            ("/odmen/audience/seo?tab=overview", "Поисковое продвижение"),
            ("/odmen/audience/reading", "Чтение книг"),
        ],
    },
    NavGroup {
        title: "Инфраструктура и безопасность",
        icon: "M4 3h16v7H4z M4 14h16v7H4z M8 6.5h.01 M8 17.5h.01 M12 6.5h5 M12 17.5h5",
        links: &[
            ("/odmen/system-mail", "Системная почта"),
            ("/odmen/security/traffic", "Активность запросов"),
            ("/odmen/storage/s3", "Хранилище S3"),
        ],
    },
];

fn icon(path: &str) -> String {
    format!(
        r#"<svg class="admin-shell__nav-icon" aria-hidden="true" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="{path}"/></svg>"#
    )
}

pub(super) fn visible_route(route: &str) -> bool {
    route != "/odmen/storage/s3" || cfg!(feature = "s3-free")
}

pub(super) fn section_title(active: &str) -> &'static str {
    if active == "/odmen" {
        return "Обзор";
    }
    GROUPS
        .iter()
        .flat_map(|group| group.links.iter())
        .find(|(route, _)| *route == active)
        .map_or("Администрирование", |(_, title)| *title)
}

fn nav_link(html: &mut String, route: &str, title: &str, active: &str) {
    let current = if route != active {
        ""
    } else if route == "/odmen" {
        r#" aria-current="page""#
    } else {
        r#" aria-current="location""#
    };
    write!(html, r#"<a href="{route}"{current}>{title}</a>"#).expect("static admin link");
}

pub(super) fn navigation(active: &str, counts: &AttentionCounts) -> String {
    let mut html = String::from(
        r#"<nav id="admin-workspace-nav" class="admin-shell__nav" aria-label="Разделы администрирования">"#,
    );
    nav_link(&mut html, "/odmen", "Обзор", active);
    for group in GROUPS {
        let open = if group.links.iter().any(|(route, _)| *route == active) {
            " open"
        } else {
            ""
        };
        write!(
            html,
            r#"<details class="admin-shell__nav-group"{open}><summary class="admin-shell__nav-title">{}<span>{}</span></summary><div class="admin-shell__nav-items">"#,
            icon(group.icon),
            group.title
        )
        .expect("static admin group");
        for (route, title) in group.links {
            if visible_route(route) {
                let count = match *route {
                    "/moderation/books/registrations" => counts.registrations,
                    "/moderation/covers" => counts.covers,
                    "/moderation/books/deletions" => counts.deletions,
                    _ => None,
                };
                if let Some(count) = count {
                    let current = if *route == active {
                        r#" aria-current="location""#
                    } else {
                        ""
                    };
                    write!(
                        html,
                        r#"<a href="{route}"{current}><span>{title}</span><span class="admin-shell__nav-count" data-queue-count="{count}">{count}</span></a>"#
                    )
                    .expect("static admin queue link");
                } else {
                    nav_link(&mut html, route, title, active);
                }
            }
        }
        html.push_str("</div></details>");
    }
    html.push_str(r#"<div class="admin-shell__nav-footer">"#);
    nav_link(&mut html, "/me", "Личный кабинет", active);
    html.push_str("</div></nav>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn existing_destinations_are_unique_and_belong_to_one_group() {
        let mut routes = BTreeSet::new();
        assert_eq!(GROUPS.len(), 7);
        for group in GROUPS {
            assert!(!group.links.is_empty());
            for &(route, title) in group.links {
                assert!(route.starts_with("/odmen/") || route.starts_with("/moderation/"));
                assert!(!title.is_empty());
                assert!(routes.insert(route), "duplicate admin destination: {route}");
                assert_eq!(section_title(route), title);
                assert_eq!(
                    visible_route(route),
                    route != "/odmen/storage/s3" || cfg!(feature = "s3-free")
                );
            }
        }
        assert_eq!(routes.len(), 32);
        assert_eq!(section_title("/odmen"), "Обзор");
        assert_eq!(section_title("/unregistered"), "Администрирование");
    }
}
