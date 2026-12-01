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
  <a href="/odmen/finance/refunds">Возвраты</a>
  <!--S3_ADMIN_LINK-->
</div>
</nav>"#;

fn navigation(active: &str) -> String {
    let storage_link = if cfg!(feature = "s3-free") {
        r#"<a href="/odmen/storage/s3">Хранилище S3</a>"#
    } else {
        ""
    };
    let nav = NAV.replace("<!--S3_ADMIN_LINK-->", storage_link);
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

pub(crate) fn landing() -> String {
    let nav = navigation("/odmen");
    format!(
        r#"<section class="admin-shell admin-shell--landing"><div class="container">
        <header class="ui-page-header"><div class="ui-page-header__content">
        <h1 class="ui-page-header__title">Администрирование TOR</h1>
        <p class="ui-page-header__text">Управление площадкой. Доступ разрешён только действующему администратору.</p>
        </div></header>{nav}</div></section>"#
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
        "/odmen/recommendations" => "Рекомендации",
        "/odmen/surprises" => "Сюрпризы",
        "/odmen/mail" => "Личные сообщения",
        "/odmen/system-mail" => "Системная почта",
        "/odmen/support" => "Поддержка",
        "/odmen/security/sessions" => "Сеансы пользователей",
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
    fn current_section_is_unique_and_routes_are_preserved() {
        let html = render("/odmen/mail", "<h1>Fixture</h1>");
        assert_eq!(html.matches("aria-current=").count(), 1);
        assert!(html.contains(r#"href="/odmen/mail" aria-current="location""#));
        assert!(html.contains(r#"href="/odmen""#));
        assert!(html.contains("<h1>Fixture</h1>"));
        assert!(html.contains(r#"aria-controls="admin-workspace-nav""#));
        assert!(html.contains(r#"class="workspace-nav-toggle__current">Личные сообщения"#));
        assert!(!landing().contains("workspace-nav-toggle__input"));
        assert_eq!(
            html.contains(r#"href="/odmen/storage/s3""#),
            cfg!(feature = "s3-free")
        );
        assert!(!html.contains("<script"));
        assert_eq!(landing().matches("aria-current=").count(), 1);
    }
}
