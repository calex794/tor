//! Shared admin route inventory and presentation; no authority or IO.
use super::AttentionCounts;
use std::fmt::Write as _;

pub(super) struct NavGroup {
    pub(super) title: &'static str,
    pub(super) entry: &'static str,
    icon: &'static str,
    pub(super) links: &'static [(&'static str, &'static str)],
}

pub(super) const GROUPS: &[NavGroup] = &[
    NavGroup {
        title: "Модерация",
        entry: "/moderation/books/registrations",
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
        entry: "/odmen/book-reports?tab=reports",
        icon: "M4 4h16v12H9l-5 5V4 M8 8h8 M8 12h5",
        links: &[
            ("/odmen/book-reports?tab=reports", "Жалобы"),
            ("/odmen/book-reports?tab=appeals", "Апелляции"),
            ("/odmen/book-reports?tab=history", "История"),
        ],
    },
    NavGroup {
        title: "Пользователи",
        entry: "/odmen/users",
        icon: "M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2 M9 3a4 4 0 1 0 0 8 4 4 0 0 0 0-8 M22 21v-2a4 4 0 0 0-3-3.87 M16 3.13a4 4 0 0 1 0 7.75",
        links: &[
            ("/odmen/users", "Все пользователи"),
            ("/odmen/support", "Поддержка"),
        ],
    },
    NavGroup {
        title: "Финансы",
        entry: "/odmen/finance/refunds",
        icon: "M3 5h16a2 2 0 0 1 2 2v12H5a2 2 0 0 1-2-2V5Z M3 9h18 M15 14h2",
        links: &[
            ("/odmen/finance/refunds", "Возвраты"),
            ("/odmen/finance/payouts", "Заявки на выплаты"),
            ("/odmen/finance/refunds?tab=history", "История"),
        ],
    },
    NavGroup {
        title: "Продвижение",
        entry: "/odmen/recommendations",
        icon: "M3 17l6-6 4 4 8-8 M15 7h6v6",
        links: &[
            ("/odmen/recommendations", "Рекомендации"),
            ("/odmen/promotion/home", "Витрины"),
            ("/odmen/promotion/editorial", "Промо книг"),
            ("/odmen/surprises", "Сюрпризы"),
            ("/odmen/recommendations/manage", "Ручные связи книг"),
        ],
    },
    NavGroup {
        title: "Аналитика",
        entry: "/odmen/audience",
        icon: "M3 3v18h18 M8 16v-4 M13 16V8 M18 16V5",
        links: &[
            ("/odmen/audience", "Аудитория"),
            ("/odmen/audience/reading", "Чтение книг"),
            ("/odmen/audience/seo?tab=overview", "SEO"),
        ],
    },
    NavGroup {
        title: "Система",
        entry: "/odmen/security/traffic",
        icon: "M4 3h16v7H4z M4 14h16v7H4z M8 6.5h.01 M8 17.5h.01 M12 6.5h5 M12 17.5h5",
        links: &[
            ("/odmen/security/traffic", "Безопасность"),
            ("/odmen/system-mail", "Системная почта"),
            ("/odmen/storage/s3", "Хранилище"),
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

fn active_tab(active: &str) -> &str {
    match active {
        "/odmen/book-reports"
        | "/odmen/free-comment-reports"
        | "/odmen/paid-comment-reports"
        | "/odmen/recommendation-reports" => "/odmen/book-reports?tab=reports",
        "/odmen/book-comment-appeals"
        | "/odmen/free-comment-appeals"
        | "/odmen/paid-comment-appeals" => "/odmen/book-reports?tab=appeals",
        "/odmen/security/sessions" | "/odmen/mail" => "/odmen/users",
        _ => active,
    }
}

fn group_for(active: &str) -> Option<&'static NavGroup> {
    let active = active_tab(active);
    GROUPS.iter().find(|group| {
        group
            .links
            .iter()
            .any(|(route, _)| *route == active && visible_route(route))
    })
}

pub(super) fn section_title(active: &str) -> &'static str {
    if active == "/odmen" {
        return "Обзор";
    }
    group_for(active).map_or("Администрирование", |group| group.title)
}

fn support_badge(count: Option<i64>) -> String {
    let count = count.filter(|value| *value > 0);
    format!(
        r#"<span class="admin-shell__nav-count admin-support-count" data-support-count aria-label="Обращения ожидают ответа"{}>{}</span>"#,
        if count.is_some() { "" } else { " hidden" },
        count.map_or_else(String::new, |value| value.to_string()),
    )
}

fn section_link(
    html: &mut String,
    route: &str,
    title: &str,
    path: &str,
    current: &str,
    count: Option<i64>,
) {
    let badge = if route == "/odmen/users" {
        support_badge(count)
    } else {
        count
            .filter(|value| *value > 0)
            .map_or_else(String::new, |count| {
                format!(
                    r#"<span class="admin-shell__nav-count" data-queue-count="{count}">{count}</span>"#
                )
            })
    };
    write!(
        html,
        r#"<a class="admin-shell__section-link" href="{route}"{current}>{}<span>{title}</span>{badge}</a>"#,
        icon(path)
    )
    .expect("static admin section");
}

pub(super) fn navigation(active: &str) -> String {
    navigation_with_review_count(active, None)
}

pub(super) fn navigation_with_review_count(active: &str, review_count: Option<i64>) -> String {
    navigation_with_counts(active, review_count, None)
}

pub(super) fn navigation_with_counts(
    active: &str,
    review_count: Option<i64>,
    support_count: Option<i64>,
) -> String {
    let mut html = String::from(
        r#"<nav id="admin-workspace-nav" class="admin-shell__nav" aria-label="Разделы администрирования">"#,
    );
    let current = if active == "/odmen" {
        r#" aria-current="page""#
    } else {
        ""
    };
    section_link(
        &mut html,
        "/odmen",
        "Обзор",
        "M3 3h7v7H3z M14 3h7v7h-7z M3 14h7v7H3z M14 14h7v7h-7z",
        current,
        None,
    );
    let selected = group_for(active);
    for group in GROUPS {
        let current = if selected.is_some_and(|item| item.entry == group.entry) {
            r#" aria-current="location""#
        } else {
            ""
        };
        let count = match group.entry {
            "/odmen/book-reports?tab=reports" => review_count,
            "/odmen/users" => support_count,
            _ => None,
        };
        section_link(
            &mut html,
            group.entry,
            group.title,
            group.icon,
            current,
            count,
        );
    }
    html.push_str(
        r#"<div class="admin-shell__nav-footer"><a href="/me">Личный кабинет</a></div></nav>"#,
    );
    html
}

/// Transitional tabs retain every existing destination until its consolidated
/// domain page is ready. They are links, not JS-only tab panels.
pub(super) fn tabs(active: &str, counts: &AttentionCounts) -> String {
    tabs_with_review_counts(active, counts, None)
}

pub(super) fn tabs_with_review_counts(
    active: &str,
    counts: &AttentionCounts,
    review_counts: Option<(i64, i64)>,
) -> String {
    tabs_with_counts(active, counts, review_counts, None)
}

pub(super) fn tabs_with_counts(
    active: &str,
    counts: &AttentionCounts,
    review_counts: Option<(i64, i64)>,
    support_count: Option<i64>,
) -> String {
    let active = active_tab(active);
    let Some(group) = group_for(active) else {
        return String::new();
    };
    let mut html = format!(
        r#"<nav class="admin-shell__tabs" aria-label="{} — подразделы">"#,
        group.title
    );
    for &(route, title) in group.links {
        if !visible_route(route) {
            continue;
        }
        let current = if route == active {
            r#" aria-current="page""#
        } else {
            ""
        };
        let count = match route {
            "/moderation/books/registrations" => counts.registrations,
            "/moderation/covers" => counts.covers,
            "/moderation/books/deletions" => counts.deletions,
            "/odmen/book-reports?tab=reports" => review_counts.map(|value| value.0),
            "/odmen/book-reports?tab=appeals" => review_counts.map(|value| value.1),
            _ => None,
        };
        write!(html, r#"<a href="{route}"{current}><span>{title}</span>"#)
            .expect("static admin tab");
        if route == "/odmen/support" {
            html.push_str(&support_badge(support_count));
        } else if let Some(count) = count.filter(|value| *value > 0) {
            write!(
                html,
                r#"<span class="admin-shell__nav-count" data-queue-count="{count}">{count}</span>"#
            )
            .expect("static queue count");
        }
        html.push_str("</a>");
    }
    html.push_str("</nav>");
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
            assert_eq!(group.links[0].0, group.entry);
            assert!(visible_route(group.entry));
            for &(route, title) in group.links {
                assert!(route.starts_with("/odmen/") || route.starts_with("/moderation/"));
                assert!(!title.is_empty());
                assert!(routes.insert(route), "duplicate admin destination: {route}");
                if visible_route(route) {
                    assert_eq!(section_title(route), group.title);
                    assert_eq!(group_for(route).map(|item| item.entry), Some(group.entry));
                }
                assert_eq!(
                    visible_route(route),
                    route != "/odmen/storage/s3" || cfg!(feature = "s3-free")
                );
            }
        }
        assert_eq!(routes.len(), 27);
        assert_eq!(section_title("/odmen/security/sessions"), "Пользователи");
        assert_eq!(section_title("/odmen/mail"), "Пользователи");
        assert!(!tabs("/odmen/users", &AttentionCounts::default())
            .contains(r#"href="/odmen/security/sessions""#));
        assert_eq!(section_title("/odmen"), "Обзор");
        assert_eq!(section_title("/unregistered"), "Администрирование");
    }
}
