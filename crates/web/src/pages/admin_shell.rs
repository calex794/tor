//! Shared administrative presentation only. Call after the route's existing authorization.
use std::fmt::Write as _;

struct NavGroup {
    title: &'static str,
    icon: &'static str,
    links: &'static [(&'static str, &'static str)],
}

const GROUPS: &[NavGroup] = &[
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

fn visible_route(route: &str) -> bool {
    route != "/odmen/storage/s3" || cfg!(feature = "s3-free")
}

fn section_title(active: &str) -> &'static str {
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

fn navigation(active: &str, counts: &AttentionCounts) -> String {
    let mut html = String::from(
        r#"<nav id="admin-workspace-nav" class="admin-shell__nav" aria-label="Разделы администрирования"><div class="admin-shell__brand">TOR <span>Администрирование</span></div>"#,
    );
    nav_link(&mut html, "/odmen", "Администрирование", active);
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

fn version_markup(sha: Option<&str>) -> String {
    let version = crate::release_version::PACKAGE_VERSION;
    match sha {
        Some(sha) => format!(
            r#"<p class="ui-page-header__text" data-testid="admin-release-version">Версия проекта: {version} · сборка <code title="{sha}" data-build-sha="{sha}">{}</code></p>"#,
            &sha[..8]
        ),
        None => format!(
            r#"<p class="ui-page-header__text" data-testid="admin-release-version">Версия проекта: {version} · сборка не определена</p>"#
        ),
    }
}

fn build_time_markup(value: Option<&str>, now: time::OffsetDateTime) -> String {
    if let Some((utc, msk, seconds)) = value.and_then(|utc| {
        let msk = crate::release_version::build_time_msk(utc)?;
        let seconds = crate::release_version::build_age_seconds(utc, now)?;
        Some((utc, msk, seconds))
    }) {
        let age = crate::release_version::build_age_text(seconds);
        format!(
            r#"<p class="ui-page-header__text" data-testid="admin-build-time">Собрано: <time datetime="{utc}">{msk}</time></p><p class="ui-page-header__text" data-testid="admin-build-age" data-build-age-seconds="{seconds}">{age}</p>"#
        )
    } else {
        r#"<p class="ui-page-header__text" data-testid="admin-build-time">Время сборки не определено</p><p class="ui-page-header__text" data-testid="admin-build-age">Возраст сборки неизвестен</p>"#
            .to_owned()
    }
}

#[derive(Default)]
pub(crate) struct AttentionCounts {
    pub covers: Option<i64>,
    pub registrations: Option<i64>,
    pub deletions: Option<i64>,
}

fn count_markup(value: Option<i64>) -> String {
    let count = value.map_or_else(|| "Нет данных".to_owned(), |count| count.to_string());
    format!(
        r#"<p class="admin-dashboard-count" data-attention-known="{}">{count}</p>"#,
        value.is_some()
    )
}

pub(crate) fn landing(counts: AttentionCounts) -> String {
    landing_with_security(counts, "<p>Нет доступной сводки безопасности VPS.</p>")
}

/// Security is fixed server-rendered markup from the authorized handler.
pub(crate) fn landing_with_security(counts: AttentionCounts, security: &str) -> String {
    let version = version_markup(crate::release_version::git_sha());
    let build_time = build_time_markup(
        crate::release_version::build_started_at(),
        time::OffsetDateTime::now_utc(),
    );
    let covers = count_markup(counts.covers);
    let registrations = count_markup(counts.registrations);
    let deletions = count_markup(counts.deletions);
    let content = format!(
        r#"<header class="ui-page-header admin-dashboard-header"><div class="ui-page-header__content">
        <h1 class="ui-page-header__title">Администрирование TOR</h1>
        <p class="ui-page-header__text">Обзор платформы и рабочие очереди.</p>
        {version}{build_time}</div></header><section class="admin-dashboard-attention" aria-label="Требует внимания">
        <h2>Требует внимания</h2>
        <div class="admin-dashboard-attention__grid">
        <article class="book-section-card" data-testid="admin-attention-covers">
        <h3>Обложки на проверке</h3>{covers}
        <a class="ui-button" href="/moderation/covers">Открыть очередь обложек</a></article>
        <article class="book-section-card" data-testid="admin-attention-registrations"><h3>Новые книги</h3>{registrations}<a class="ui-button" href="/moderation/books/registrations">Рассмотреть заявки</a></article>
        <article class="book-section-card" data-testid="admin-attention-deletions"><h3>Удаление книг</h3>{deletions}<a class="ui-button" href="/moderation/books/deletions">Проверить заявки на удаление</a></article>
        <article class="book-section-card"><h3>Обращения</h3><p>Статусы в списке поддержки</p><a class="ui-button" href="/odmen/support">Перейти к обращениям</a></article>
        </div></section>
        <section class="admin-dashboard-attention" aria-label="Диагностика">
        <h2>Диагностика и безопасность</h2>
        {security}
        <div class="admin-dashboard-shortcuts">
        <a href="/odmen/security/traffic">Активность запросов <span>VPS, история и счётчики процесса</span></a>
        <a href="/odmen/system-mail">Системная почта <span>Доставка и настройки</span></a>
        <a href="/odmen/security/sessions">Сеансы пользователей <span>Проверка и отзыв</span></a>
        </div></section>"#
    );
    render_shell("/odmen", &content, true, &counts)
}

/// `active` is a trusted section route selected by the authorized handler.
/// `content` is existing server-rendered, escaped page markup, not raw user text.
pub(crate) fn render(active: &str, content: &str) -> String {
    render_shell(active, content, false, &AttentionCounts::default())
}

fn render_shell(active: &str, content: &str, landing: bool, counts: &AttentionCounts) -> String {
    let nav = navigation(active, counts);
    let title = section_title(active);
    let class = if landing {
        "admin-shell admin-shell--landing"
    } else {
        "admin-shell"
    };
    format!(
        r#"<section class="{class}"><div class="container admin-shell__layout">
        <div class="admin-shell__navigation">
        <input class="workspace-nav-toggle__input" type="checkbox" id="admin-workspace-nav-toggle" aria-label="Разделы администрирования" aria-controls="admin-workspace-nav">
        <label class="workspace-nav-toggle__label" for="admin-workspace-nav-toggle">
        <span class="workspace-nav-toggle__current">{title}</span><span class="workspace-nav-toggle__action">Разделы</span>
        </label>{nav}</div><div class="admin-shell__content">{content}</div>
        </div></section>"#
    )
}

/// The caller must pass the administrator flag from the verified session,
/// never from a URL, form field, or the presence of a moderator role.
pub(crate) fn moderation_layout(
    administrator: bool,
    active: &str,
    title: &str,
    description: &str,
    content: &str,
) -> axum::response::Html<String> {
    moderation_layout_with_counts(
        administrator,
        active,
        title,
        description,
        content,
        AttentionCounts::default(),
    )
}

pub(crate) fn moderation_layout_with_counts(
    administrator: bool,
    active: &str,
    title: &str,
    description: &str,
    content: &str,
    counts: AttentionCounts,
) -> axum::response::Html<String> {
    if administrator {
        super::layout(
            title,
            description,
            &render_shell(active, content, false, &counts),
        )
    } else {
        super::layout(title, description, content)
    }
}

/// Shared navigation for already authorized moderation pages.
/// No admin-only destinations and no fabricated counts.
pub(crate) fn moderation_navigation(
    active: &str,
    counts: &AttentionCounts,
    history: bool,
) -> String {
    let mut html = String::new();
    let links = [
        (
            "/moderation/books/registrations",
            "Регистрация",
            counts.registrations,
        ),
        ("/moderation/covers", "Обложки", counts.covers),
        ("/moderation/books/deletions", "Удаление", counts.deletions),
        ("/moderation/books/control", "Контроль", None),
        (
            "/moderation/books/reviews",
            "Журнал рассмотренных заявок",
            None,
        ),
        ("/moderation/books/alerts", "Сигналы ожидания", None),
        ("/moderation/layers/covers", "Обложки пакетов", None),
        ("/moderation/teams/media", "Изображения команд", None),
    ];
    html.push_str(r#"<nav class="moderation-queues" aria-label="Очереди модератора">"#);
    for (index, (route, label, count)) in links.into_iter().enumerate() {
        if index == 4 {
            html.push_str(
                r#"</nav><nav class="mod-tools" aria-label="Дополнительные разделы модерации">"#,
            );
        }
        let current = if route != active {
            ""
        } else if history {
            r#" aria-current="location""#
        } else {
            r#" aria-current="page""#
        };
        let label = match count {
            Some(count) => format!("{label} ({count})"),
            None => label.to_owned(),
        };
        write!(html, r#"<a href="{route}"{current}>{label}</a>"#).expect("static moderation link");
    }
    html.push_str("</nav>");
    html
}

/// Shared history view for already authorized moderators or administrators.
/// Moderator navigation never includes administrator-only destinations.
pub(crate) fn moderation_history_layout(
    administrator: bool,
    active: &str,
    title: &str,
    description: &str,
    content: &str,
) -> axum::response::Html<String> {
    if administrator {
        return moderation_layout(true, active, title, description, content);
    }
    let nav = moderation_navigation(active, &AttentionCounts::default(), true);
    super::layout(
        title,
        description,
        &format!(
            r#"<section class="me-page moderation-workspace"><div class="container">{nav}{content}</div></section>"#
        ),
    )
}

/// Shared layout for authorized audience and exposure reports.
pub(crate) fn audience_layout(
    title: &str,
    description: &str,
    content: &str,
) -> axum::response::Html<String> {
    crate::header_nav::with_verified_header(|| {
        super::layout(title, description, &render("/odmen/audience", content))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorized_report_outside_the_navigation_layer_has_a_member_header() {
        let report = audience_layout("Показы", "Отчёт", "<h1>Показы</h1>").0;
        assert!(report.contains("site-account-menu__trigger"));
        assert!(!report.contains(r#"href="/login""#));
        assert!(!report.contains("csrf_token"));
    }

    #[test]
    fn release_version_shows_short_and_full_sha_or_explicit_unknown() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let known = version_markup(Some(sha));
        assert!(known.contains(&format!(
            "Версия проекта: {}",
            crate::release_version::PACKAGE_VERSION
        )));
        assert!(known.contains(&format!("data-build-sha=\"{sha}\"")));
        assert!(known.contains(">01234567</code>"));
        let unknown = version_markup(None);
        assert!(unknown.contains("сборка не определена"));
        assert!(!unknown.contains("data-build-sha"));
        assert!(
            landing(AttentionCounts::default()).contains("data-testid=\"admin-release-version\"")
        );
    }

    #[test]
    fn build_time_shows_moscow_minute_or_explicit_unknown() {
        let now = time::macros::datetime!(2027-01-01 00:00 UTC);
        let known = build_time_markup(Some("2026-12-31T21:59:00Z"), now);
        assert!(
            known.contains(r#"data-build-age-seconds="7260">С момента сборки: 2 часа 1 минута"#)
        );
        assert!(known
            .contains(r#"<time datetime="2026-12-31T21:59:00Z">01.01.2027 в 00:59 МСК</time>"#));
        for value in [None, Some("<script>"), Some("2026-12-31T21:59:00+03:00")] {
            let unknown = build_time_markup(value, now);
            assert!(unknown.contains("Возраст сборки неизвестен"));
            assert!(!unknown.contains("data-build-age-seconds"));
            assert!(unknown.contains("Время сборки не определено"));
            assert!(!unknown.contains("<time"));
            assert!(!unknown.contains("<script>"));
        }
        assert!(landing(AttentionCounts::default()).contains("data-testid=\"admin-build-time\""));
    }

    #[test]
    fn landing_distinguishes_known_zero_from_unavailable() {
        let known = landing(AttentionCounts {
            covers: Some(0),
            registrations: Some(4),
            deletions: Some(2),
        });
        assert!(known.contains(r#"data-attention-known="true">0</p>"#));
        let unknown = landing(AttentionCounts::default());
        assert!(unknown.contains(r#"data-attention-known="false">Нет данных</p>"#));
        assert!(known.contains(r#"data-attention-known="true">4</p>"#));
        assert!(known.contains(r#"data-attention-known="true">2</p>"#));
        assert_eq!(
            unknown.matches(r#"data-attention-known="false""#).count(),
            3
        );
        let nonzero = landing(AttentionCounts {
            covers: Some(17),
            ..AttentionCounts::default()
        });
        assert!(nonzero.contains(r#"data-attention-known="true">17</p>"#));
        assert!(unknown.contains("Требует внимания"));
        assert!(unknown.contains("/odmen/finance/payouts"));
        assert!(unknown.contains("/odmen/audience/reading"));
        assert!(unknown.contains("/moderation/books/alerts"));
    }

    #[test]
    fn moderation_navigation_uses_only_known_queue_counts() {
        let counts = AttentionCounts {
            registrations: Some(12),
            covers: Some(0),
            deletions: None,
        };
        let html = navigation("/moderation/covers", &counts);
        assert!(html.contains(r#"data-queue-count="12">12</span>"#));
        assert!(html.contains(r#"data-queue-count="0">0</span>"#));
        assert_eq!(html.matches("data-queue-count=").count(), 2);
        assert_eq!(html.matches("aria-current=").count(), 1);
    }

    #[test]
    fn traffic_page_has_a_unique_current_section() {
        let html = render("/odmen/security/traffic", "<h1>Fixture</h1>");
        assert_eq!(html.matches("aria-current=").count(), 1);
        assert!(html.contains(r#"href="/odmen/security/traffic" aria-current="location""#));
        assert!(landing(AttentionCounts::default()).contains(r#"href="/odmen/security/traffic""#));
    }

    #[test]
    fn shared_navigation_keeps_all_existing_destinations_and_opens_active_group() {
        let overview = navigation("/odmen", &AttentionCounts::default());
        assert_eq!(overview.matches("<details ").count(), GROUPS.len());
        assert!(!overview.contains(r#"class="admin-shell__nav-group" open"#));
        for group in GROUPS {
            for (route, _) in group.links {
                if !visible_route(route) {
                    continue;
                }
                let destination = format!(r#"href="{route}""#);
                assert_eq!(overview.matches(&destination).count(), 1);
                let current = navigation(route, &AttentionCounts::default());
                assert_eq!(current.matches("aria-current=").count(), 1);
                assert_eq!(
                    current
                        .matches(r#"class="admin-shell__nav-group" open"#)
                        .count(),
                    1
                );
                assert!(current.contains(&format!(r#"{destination} aria-current="location""#)));
            }
        }
    }

    #[test]
    fn moderator_layout_does_not_expose_administrator_navigation() {
        let route = "/moderation/books/registrations";
        let moderator = moderation_layout(false, route, "Test", "Test", "<h1>Queue</h1>").0;
        assert!(!moderator.contains("admin-workspace-nav"));
        let admin = moderation_layout(true, route, "Test", "Test", "<h1>Queue</h1>").0;
        assert!(admin.contains(r#"href="/moderation/books/registrations" aria-current="location""#));
        assert!(admin.contains("admin-workspace-nav"));
    }

    #[test]
    fn moderation_navigation_has_one_active_route_and_no_fake_counts() {
        for (route, _) in GROUPS[0].links {
            for history in [false, true] {
                let nav = moderation_navigation(route, &AttentionCounts::default(), history);
                assert_eq!(nav.matches("aria-current=").count(), 1);
                assert_eq!(nav.matches("class=\"moderation-queues\"").count(), 1);
                assert_eq!(nav.matches("class=\"mod-tools\"").count(), 1);
                assert!(!nav.contains("href=\"/odmen"));
                assert!(!nav.contains("(0)"));
                for (destination, _) in GROUPS[0].links {
                    assert_eq!(nav.matches(&format!(r#"href="{destination}""#)).count(), 1);
                }
            }
        }
        let counts = AttentionCounts {
            registrations: Some(0),
            covers: Some(7),
            deletions: None,
        };
        let nav = moderation_navigation("/moderation/covers", &counts, false);
        assert!(nav.contains("Регистрация (0)"));
        assert!(nav.contains("Обложки (7)"));
        assert!(!nav.contains("Удаление ("));
        assert!(nav.contains(r#"href="/moderation/covers" aria-current="page""#));
    }

    #[test]
    fn moderation_history_has_a_role_specific_shared_navigation() {
        let route = "/moderation/covers";
        let moderator =
            moderation_history_layout(false, route, "Test", "Test", "<h1>History</h1>").0;
        assert!(moderator.contains("class=\"moderation-queues\""));
        assert!(moderator.contains("href=\"/moderation/covers\" aria-current=\"location\""));
        assert!(!moderator.contains("admin-workspace-nav"));
        assert!(!moderator.contains("href=\"/odmen/book-reports\""));
        let admin = moderation_history_layout(true, route, "Test", "Test", "<h1>History</h1>").0;
        assert!(admin.contains("admin-workspace-nav"));
        assert!(admin.contains("href=\"/moderation/covers\" aria-current=\"location\""));
    }

    #[test]
    fn current_section_is_unique_and_routes_are_preserved() {
        let html = render("/odmen/mail", "<h1>Fixture</h1>");
        assert_eq!(html.matches("aria-current=").count(), 1);
        assert!(html.contains(r#"href="/odmen/mail" aria-current="location""#));
        assert!(html.contains(r#"href="/odmen""#));
        assert!(html.contains("<h1>Fixture</h1>"));
        assert!(html.contains(r#"aria-controls="admin-workspace-nav""#));
        assert!(html.contains(r#"class="workspace-nav-toggle__current">Личные сообщения"#));
        assert!(landing(AttentionCounts::default()).contains("workspace-nav-toggle__input"));
        assert!(!landing(AttentionCounts::default()).contains("Рабочие направления"));
        assert!(html.contains(r#"<details class="admin-shell__nav-group" open>"#));
        assert_eq!(
            html.contains(r#"href="/odmen/storage/s3""#),
            cfg!(feature = "s3-free")
        );
        assert!(!html.contains("<script"));
        assert_eq!(
            landing(AttentionCounts::default())
                .matches("aria-current=")
                .count(),
            1
        );
    }
}
