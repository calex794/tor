//! BOOK-V14-06: book-only navigation, native theme control and footer.
//! The existing strict book CSP and authenticated account controls are retained.
use super::{auth_cookies, pages::escape_html, AppState};
use axum::{
    http::{header, HeaderValue, StatusCode, Uri},
    response::{Html, IntoResponse, Response},
};

const SEARCH: &str = r#"<form class="book-v14-header-search" action="/catalog" method="get" role="search"><button type="submit" aria-label="Найти"><svg aria-hidden="true" width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="10.5" cy="10.5" r="6.5"/><path d="m16 16 5 5"/></svg></button><input type="search" name="q" maxlength="80" placeholder="Поиск книг, авторов, жанров…" aria-label="Поиск по каталогу"><input type="hidden" name="sort" value="relevance"></form>"#;
const NAV: &str = r#"<a class="site-nav__link" href="/catalog?sort=newest">Новинки</a><a class="site-nav__link" href="/#home-day">Популярное</a><a class="site-nav__link" href="/collections">Коллекции</a>"#;

fn query_without_theme(uri: &Uri) -> String {
    uri.query()
        .unwrap_or_default()
        .split('&')
        .filter(|pair| !pair.is_empty() && pair.split('=').next() != Some("ui_theme"))
        .collect::<Vec<_>>()
        .join("&")
}

fn theme_url(uri: &Uri, value: &str) -> String {
    let query = query_without_theme(uri);
    if query.is_empty() {
        format!("{}?ui_theme={value}", uri.path())
    } else {
        format!("{}?ui_theme={value}&{query}", uri.path())
    }
}

fn return_path(uri: &Uri) -> String {
    let query = query_without_theme(uri);
    if query.is_empty() {
        uri.path().to_owned()
    } else {
        format!("{}?{query}", uri.path())
    }
}

/// No new route, no script and no account mutation. Called only after the
/// canonical /books/{id} path check. Preserve the current TOC cursor/view.
pub(super) fn theme_response(state: &AppState, uri: &Uri) -> Option<Response> {
    let mut values = uri
        .query()?
        .split('&')
        .filter_map(|pair| pair.strip_prefix("ui_theme="));
    let value = values.next()?;
    if values.next().is_some() || !matches!(value, "light" | "dark" | "system") {
        return Some(auth_cookies::private_response(StatusCode::BAD_REQUEST, &[]));
    }
    let secure = state
        .follow_control
        .as_ref()
        .is_some_and(|control| control.browser_context().1.secure);
    let secure = if secure { "; Secure" } else { "" };
    let cookie = HeaderValue::from_str(&format!(
        "tor-ui-theme-v1={value}; Path=/; Max-Age=31536000; SameSite=Lax{secure}"
    ))
    .ok()?;
    let location = HeaderValue::from_str(&return_path(uri)).ok()?;
    Some(
        (
            StatusCode::SEE_OTHER,
            [
                (header::LOCATION, location),
                (header::SET_COOKIE, cookie),
                (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            ],
        )
            .into_response(),
    )
}

fn theme(uri: &Uri) -> String {
    format!(
        r#"<details class="book-v14-theme"><summary aria-label="Цветовая тема" title="Цветовая тема"><svg aria-hidden="true" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round"><path d="M20.9 13A9 9 0 0 1 11 3.1 9 9 0 1 0 20.9 13Z"/></svg></summary><nav aria-label="Цветовая тема"><a href="{}">Светлая</a><a href="{}">Тёмная</a><a href="{}">Системная</a></nav></details>"#,
        escape_html(&theme_url(uri, "light")),
        escape_html(&theme_url(uri, "dark")),
        escape_html(&theme_url(uri, "system"))
    )
}

pub(super) fn decorate(html: Html<String>, uri: &Uri) -> Html<String> {
    let mut body = html.0;
    // Keep only the book-specific native header search on Book pages.
    if let Some(start) = body.find(r#"<form class="site-header-search""#)
        && let Some(end) = body[start..].find("</form>")
    {
        body.replace_range(start..start + end + "</form>".len(), "");
    }
    body = body.replacen(
        r#"<a class="site-nav__link" href="/catalog">Каталог</a>"#,
        &format!(r#"<a class="site-nav__link" href="/catalog">Каталог</a>{NAV}"#),
        1,
    );
    body = body.replacen(
        r#"<a class="site-mobile-nav__link" href="/catalog">Каталог</a>"#,
        r#"<a class="site-mobile-nav__link" href="/catalog">Каталог</a><a class="site-mobile-nav__link" href="/catalog?sort=newest">Новинки</a><a class="site-mobile-nav__link" href="/#home-day">Популярное</a><a class="site-mobile-nav__link" href="/collections">Коллекции</a>"#,
        1,
    );
    body = body.replacen(
        r#"<div class="site-header__auth">"#,
        &format!(r#"{SEARCH}<div class="site-header__auth">{}"#, theme(uri)),
        1,
    );
    // The existing account renderer has already proved the session. Do not
    // infer login from a cookie or add a new notification authority.
    if body.contains(r#"class="site-account-menu book-v14-account""#) {
        body = body.replacen(
            r#"<div class="site-account-menu book-v14-account">"#,
            r#"<a class="book-v14-alerts" href="/me/library?view=updates" aria-label="Обновления книг" title="Обновления книг"><svg aria-hidden="true" width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7"><path d="M18 8a6 6 0 0 0-12 0c0 7-3 7-3 9h18c0-2-3-2-3-9m-8 12a2 2 0 0 0 4 0"/></svg></a><div class="site-account-menu book-v14-account">"#,
            1,
        );
    }
    if let Some(start) = body.find(r#"<footer class="site-footer""#)
        && let Some(end) = body[start..].find("</footer>")
    {
        body.replace_range(
            start..start + end + "</footer>".len(),
            include_str!("../templates/book_v14_footer.html"),
        );
    }
    Html(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_theme_links_preserve_book_query_without_duplicates() {
        let uri: Uri = "/books/42?limit=30&after=abc&view=reader&ui_theme=dark"
            .parse()
            .unwrap();
        assert_eq!(
            return_path(&uri),
            "/books/42?limit=30&after=abc&view=reader"
        );
        assert_eq!(
            theme_url(&uri, "light"),
            "/books/42?ui_theme=light&limit=30&after=abc&view=reader"
        );
        assert!(theme(&uri).contains("ui_theme=dark&amp;limit=30&amp;after=abc&amp;view=reader"));
    }

    #[test]
    fn book_header_replaces_global_search_without_duplicating_it() {
        let uri: Uri = "/books/42".parse().unwrap();
        let html = Html(
            r#"<form class="site-header-search" action="/catalog"></form><div class="site-header__auth">"#.to_owned(),
        );
        let body = decorate(html, &uri).0;
        assert!(!body.contains("site-header-search"));
        assert_eq!(body.matches(r#"action="/catalog""#).count(), 1);
        assert!(body.contains(r#"name="sort" value="relevance""#));
    }

    #[test]
    fn real_book_shell_uses_native_navigation_and_no_fake_legal_targets() {
        let uri: Uri = "/books/42".parse().unwrap();
        let html = Html(
            r#"<a class="site-nav__link" href="/catalog">Каталог</a><div class="site-header__auth"><div class="site-account-menu book-v14-account"></div></div><footer class="site-footer">Old</footer>"#.to_owned()
        );
        let body = decorate(html, &uri).0;
        assert!(body.contains(r#"action="/catalog" method="get""#));
        assert!(body.contains(r#"href="/books/42?ui_theme=dark""#));
        assert!(body.contains(r#"href="/me/library?view=updates""#));
        assert!(body.contains("book-v14-footer__grid"));
        assert!(!body.contains("Old"));
        assert!(!body.contains("href=\"#info-"));
        assert!(!body.contains("<script"));
    }
}
