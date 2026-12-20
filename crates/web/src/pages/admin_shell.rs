//! Shared administrative presentation only. Call after the route's existing authorization.
const NAV: &str = r#"<nav id="admin-workspace-nav" class="admin-shell__nav" aria-label="Разделы администрирования">
<div class="admin-shell__nav-group">
  <p class="admin-shell__nav-title">Обзор</p>
  <a href="/odmen">Администрирование</a>
  <a href="/me">Личный кабинет</a>
</div>
<div class="admin-shell__nav-group">
  <p class="admin-shell__nav-title">Аудитория и продвижение</p>
  <a href="/odmen/audience">Аудитория</a>
  <a href="/odmen/promotion/editorial">Редакционное продвижение</a>
  <a href="/odmen/promotion/home">Настройки книжной витрины</a>
  <a href="/odmen/recommendations">Рекомендации</a>
  <a href="/odmen/surprises">Сюрпризы</a>
</div>
<div class="admin-shell__nav-group">
  <p class="admin-shell__nav-title">Общение</p>
  <a href="/odmen/mail">Личные сообщения</a>
  <a href="/odmen/system-mail">Системная почта</a>
  <a href="/odmen/support">Поддержка</a>
</div>
<div class="admin-shell__nav-group">
  <p class="admin-shell__nav-title">Безопасность и финансы</p>
  <a href="/odmen/security/sessions">Сеансы пользователей</a>
  <a href="/odmen/security/traffic">Активность запросов</a>
  <a href="/odmen/finance/refunds">Возвраты</a>
  <!--S3_ADMIN_LINK-->
</div>
</nav>"#;

// The landing page groups the same existing tools by work, not URL namespace.
const DASHBOARD_NAV: &str = r#"<nav class="admin-shell__nav admin-dashboard-nav" aria-label="Разделы администрирования">
<div class="admin-shell__nav-group">
  <h2 class="admin-shell__nav-title">Люди и контент</h2>
  <a href="/moderation/books/registrations">Регистрация книг</a><p>Проверка новых книг перед публикацией.</p>
  <a href="/moderation/covers">Обложки</a><p>Проверка новых обложек.</p>
  <a href="/moderation/books/alerts">Сигналы ожидания</a><p>Заявки, которые ждут решения.</p>
  <a href="/moderation/books/reviews">Журнал решений</a><p>История рассмотренных заявок.</p>
  <a href="/odmen/support">Поддержка</a><p>Обращения пользователей и ответы.</p>
  <a href="/odmen/mail">Личные сообщения</a><p>Работа с административной перепиской.</p>
</div>
<div class="admin-shell__nav-group">
  <h2 class="admin-shell__nav-title">Публикация, доступ и деньги</h2>
  <a href="/moderation/books/control">Контроль книг</a><p>Видимость и ограничения доступа.</p>
  <a href="/moderation/books/deletions">Удаление книг</a><p>Рассмотрение заявок на удаление.</p>
  <a href="/odmen/finance/refunds">Возвраты</a><p>Проверка и обработка денежных возвратов.</p>
  <a href="/odmen/finance/payouts">Заявки на резерв</a><p>Резервы и внутренние проводки переводчиков.</p>
</div>
<div class="admin-shell__nav-group">
  <h2 class="admin-shell__nav-title">Продвижение и аналитика</h2>
  <a href="/odmen/recommendations">Рекомендации</a><p>Настройка долей и модели выдачи.</p>
  <a href="/odmen/promotion/editorial">Редакционное продвижение</a><p>Назначения, расписание и предпросмотр.</p>
  <a href="/odmen/promotion/home">Настройки книжной витрины</a><p>Версии параметров выдачи и восстановление.</p>
  <a href="/odmen/surprises">Сюрпризы</a><p>Настройки случайных открытий.</p>
  <a href="/odmen/audience">Аудитория</a><p>Отчёты и качество данных.</p>
  <a href="/odmen/audience/reading">Чтение книг</a><p>Время чтения и активность по книгам.</p>
</div>
<div class="admin-shell__nav-group">
  <h2 class="admin-shell__nav-title">Инфраструктура и безопасность</h2>
  <a href="/odmen/system-mail">Системная почта</a><p>Состояние и настройка доставки.</p>
  <a href="/odmen/security/sessions">Сеансы пользователей</a><p>Проверка и отзыв сеансов.</p>
  <a href="/odmen/security/traffic">Активность запросов</a><p>Счётчики текущего процесса, без журналов посетителей.</p>
  <!--S3_ADMIN_LINK-->
</div>
<div class="admin-shell__nav-group admin-dashboard-navigation">
  <p class="admin-shell__nav-title">Навигация</p>
  <a href="/odmen">Администрирование</a>
  <a href="/me">Личный кабинет</a>
</div>
</nav>"#;

fn navigation(active: &str) -> String {
    let storage_link = if cfg!(feature = "s3-free") {
        r#"<a href="/odmen/storage/s3">Хранилище S3</a>"#
    } else {
        ""
    };
    let template = if active == "/odmen" {
        DASHBOARD_NAV
    } else {
        NAV
    };
    let nav = template.replace("<!--S3_ADMIN_LINK-->", storage_link);
    // Compare complete anchors; do not infer access from the URL or role labels.
    let anchor = format!(r#"<a href="{active}">"#);
    let current = if active == "/odmen" {
        "page"
    } else {
        "location"
    };
    nav.replace(
        &anchor,
        &format!(r#"<a href="{active}" aria-current="{current}">"#),
    )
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

pub(crate) fn landing(pending_covers: Option<i64>) -> String {
    let nav = navigation("/odmen");
    let version = version_markup(crate::release_version::git_sha());
    let covers = pending_covers.map_or_else(|| "Нет данных".to_owned(), |count| count.to_string());
    format!(
        r#"<section class="admin-shell admin-shell--landing"><div class="container">
        <header class="ui-page-header"><div class="ui-page-header__content">
        <h1 class="ui-page-header__title">Администрирование TOR</h1>
        <p class="ui-page-header__text">Управление площадкой. Доступ разрешён только действующему администратору.</p>
        {version}</div></header><section class="admin-dashboard-attention" aria-label="Требует внимания">
        <h2>Требует внимания</h2>
        <div class="admin-dashboard-attention__grid">
        <article class="book-section-card" data-testid="admin-attention-covers">
        <h3>Обложки на проверке</h3><p class="admin-dashboard-count" data-attention-known="{}">{covers}</p>
        <a class="ui-button" href="/moderation/covers">Открыть очередь обложек</a></article>
        <article class="book-section-card"><h3>Новые книги</h3><p>Список заявок в очереди</p><a class="ui-button" href="/moderation/books/registrations">Рассмотреть заявки</a></article>
        <article class="book-section-card"><h3>Удаление книг</h3><p>Проверка ожидающих решений</p><a class="ui-button" href="/moderation/books/deletions">Проверить заявки на удаление</a></article>
        <article class="book-section-card"><h3>Обращения</h3><p>Статусы в списке поддержки</p><a class="ui-button" href="/odmen/support">Перейти к обращениям</a></article>
        </div></section><h2 class="admin-dashboard-sections-title">Рабочие направления</h2>{nav}</div></section>"#,
        pending_covers.is_some()
    )
}

/// `active` is a trusted section route selected by the authorized handler.
/// `content` is existing server-rendered, escaped page markup, not raw user text.
pub(crate) fn render(active: &str, content: &str) -> String {
    let nav = navigation(active);
    let title = match active {
        "/odmen" => "Администрирование",
        "/me" => "Личный кабинет",
        "/odmen/audience" => "Аудитория",
        "/odmen/promotion/editorial" => "Редакционное продвижение",
        "/odmen/promotion/home" => "Настройки книжной витрины",
        "/odmen/recommendations" => "Рекомендации",
        "/odmen/surprises" => "Сюрпризы",
        "/odmen/mail" => "Личные сообщения",
        "/odmen/system-mail" => "Системная почта",
        "/odmen/support" => "Поддержка",
        "/odmen/security/sessions" => "Сеансы пользователей",
        "/odmen/security/traffic" => "Активность запросов",
        "/odmen/finance/refunds" => "Возвраты",
        "/odmen/storage/s3" => "Хранилище S3",
        _ => "Администрирование",
    };
    format!(
        r#"<section class="admin-shell"><div class="container admin-shell__layout">
        <div class="admin-shell__navigation">
        <input class="workspace-nav-toggle__input" type="checkbox" id="admin-workspace-nav-toggle" aria-label="Разделы администрирования" aria-controls="admin-workspace-nav">
        <label class="workspace-nav-toggle__label" for="admin-workspace-nav-toggle">
        <span class="workspace-nav-toggle__current">{title}</span><span class="workspace-nav-toggle__action">Разделы</span>
        </label>{nav}</div><div class="admin-shell__content">{content}</div>
        </div></section>"#
    )
}

/// Shared layout for authorized audience and exposure reports.
pub(crate) fn audience_layout(
    title: &str,
    description: &str,
    content: &str,
) -> axum::response::Html<String> {
    super::layout(title, description, &render("/odmen/audience", content))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(landing(None).contains("data-testid=\"admin-release-version\""));
    }

    #[test]
    fn landing_distinguishes_known_zero_from_unavailable() {
        let known = landing(Some(0));
        assert!(known.contains(r#"data-attention-known="true">0</p>"#));
        let unknown = landing(None);
        assert!(unknown.contains(r#"data-attention-known="false">Нет данных</p>"#));
        let nonzero = landing(Some(17));
        assert!(nonzero.contains(r#"data-attention-known="true">17</p>"#));
        assert!(unknown.contains("Требует внимания"));
        assert!(unknown.contains("/odmen/finance/payouts"));
        assert!(unknown.contains("/odmen/audience/reading"));
        assert!(unknown.contains("/moderation/books/alerts"));
    }

    #[test]
    fn traffic_page_has_a_unique_current_section() {
        let html = render("/odmen/security/traffic", "<h1>Fixture</h1>");
        assert_eq!(html.matches("aria-current=").count(), 1);
        assert!(html.contains(r#"href="/odmen/security/traffic" aria-current="location""#));
        assert!(landing(None).contains(r#"href="/odmen/security/traffic""#));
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
        assert!(!landing(None).contains("workspace-nav-toggle__input"));
        assert_eq!(
            html.contains(r#"href="/odmen/storage/s3""#),
            cfg!(feature = "s3-free")
        );
        assert!(!html.contains("<script"));
        assert_eq!(landing(None).matches("aria-current=").count(), 1);
    }
}
