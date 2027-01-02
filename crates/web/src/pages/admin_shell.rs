//! Shared administrative presentation only. Call after the route's existing authorization.
use std::fmt::Write as _;

mod nav;
pub(crate) mod queue_card;
use nav::{navigation, section_title, tabs};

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
    landing_with_security_and_support(counts, security, None)
}

pub(crate) fn landing_with_security_and_support(
    counts: AttentionCounts,
    security: &str,
    support: Option<i64>,
) -> String {
    let version = version_markup(crate::release_version::git_sha());
    let build_time = build_time_markup(
        crate::release_version::build_started_at(),
        time::OffsetDateTime::now_utc(),
    );
    let covers = count_markup(counts.covers);
    let registrations = count_markup(counts.registrations);
    let deletions = count_markup(counts.deletions);
    let support_markup = count_markup(support);
    let content = format!(
        r#"<header class="ui-page-header admin-dashboard-header"><div class="ui-page-header__content">
        <h1 class="admin-dashboard-heading">Обзор</h1>
        {version}<div class="admin-dashboard-build-meta">{build_time}</div></div></header><section class="admin-dashboard-attention" aria-label="Требует внимания">
        <h2>Требует внимания</h2>
        <div class="admin-dashboard-attention__grid">
        <article class="book-section-card" data-testid="admin-attention-covers">
        <h3>Обложки на проверке</h3>{covers}
        <a class="ui-button" href="/moderation/covers">Открыть очередь обложек</a></article>
        <article class="book-section-card" data-testid="admin-attention-registrations"><h3>Новые книги</h3>{registrations}<a class="ui-button" href="/moderation/books/registrations">Рассмотреть заявки</a></article>
        <article class="book-section-card" data-testid="admin-attention-deletions"><h3>Удаление книг</h3>{deletions}<a class="ui-button" href="/moderation/books/deletions">Проверить заявки на удаление</a></article>
        <article class="book-section-card" data-testid="admin-attention-support"><h3>Обращения ожидают ответа</h3>{support_markup}<a class="ui-button" href="/odmen/support?state=waiting">Перейти к обращениям</a></article>
        </div></section>
        <section class="admin-dashboard-attention" aria-label="Диагностика">
        <h2>Диагностика и безопасность</h2>
        {security}
        <div class="admin-dashboard-shortcuts">
        <a href="/odmen/security/traffic">Активность запросов <span>VPS, история и счётчики процесса</span></a>
        <a href="/odmen/system-mail">Системная почта <span>Доставка и настройки</span></a>
        <a href="/odmen/users">Пользователи <span>Сеансы в карточке аккаунта</span></a>
        </div></section>"#
    );
    if support.is_none() {
        render_shell("/odmen", &content, true, &counts)
    } else {
        let nav = nav::navigation_with_counts("/odmen", None, support);
        render_shell_parts("/odmen", &content, true, &nav, "")
    }
}

/// `active` is a trusted section route selected by the authorized handler.
/// `content` is existing server-rendered, escaped page markup, not raw user text.
pub(crate) fn render(active: &str, content: &str) -> String {
    render_shell(active, content, false, &AttentionCounts::default())
}

fn render_shell(active: &str, content: &str, landing: bool, counts: &AttentionCounts) -> String {
    let nav = navigation(active);
    let tabs = tabs(active, counts);
    render_shell_parts(active, content, landing, &nav, &tabs)
}

/// Counts come only from the same authorized review snapshot as the page.
pub(crate) fn render_review_workspace(
    active: &str,
    content: &str,
    reports: i64,
    appeals: i64,
) -> String {
    let nav = nav::navigation_with_review_count(active, reports.checked_add(appeals));
    let tabs = nav::tabs_with_review_counts(
        active,
        &AttentionCounts::default(),
        Some((reports, appeals)),
    );
    render_shell_parts(active, content, false, &nav, &tabs)
}

/// An optional authorized count is never converted to a fabricated zero.
pub(crate) fn render_support_workspace(
    active: &str,
    content: &str,
    support: Option<i64>,
) -> String {
    let nav = nav::navigation_with_counts(active, None, support);
    let tabs = nav::tabs_with_counts(active, &AttentionCounts::default(), None, support);
    render_shell_parts(active, content, false, &nav, &tabs)
}

fn render_shell_parts(active: &str, content: &str, landing: bool, nav: &str, tabs: &str) -> String {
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
        </label>{nav}</div><div class="admin-shell__content">{tabs}{content}</div>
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
mod tests;
