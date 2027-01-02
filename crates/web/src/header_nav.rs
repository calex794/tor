//! Session-aware navigation for server-rendered pages.
//! The session is checked only on HTML-like GET routes, and never grants access.
use axum::{
    extract::{Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::Response,
    Router,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use sha2::{Digest, Sha256};
use tor_accounts::{repositories::PgAccounts, services::security::session_token_digest};

use crate::auth_cookies::CookiePolicy;

mod account_sections;
pub(crate) use account_sections::AccountSections;

#[derive(Clone, Default)]
struct Visitor {
    authenticated: bool,
    administrator: bool,
    can_create_books: bool,
    can_manage_layers: bool,
    account_sections: AccountSections,
    display_name: Option<String>,
    search_scope: Option<String>,
    search_enabled: bool,
    csrf: Option<String>,
    auth_dialog: bool,
}

tokio::task_local! {
    static VISITOR: Visitor;
}

#[derive(Clone)]
struct NavigationState {
    accounts: PgAccounts,
    cookies: CookiePolicy,
}

pub(crate) fn instrument(app: Router, accounts: PgAccounts, cookies: CookiePolicy) -> Router {
    crate::pages::site_theme::instrument(app.layer(axum::middleware::from_fn_with_state(
        NavigationState { accounts, cookies },
        with_visitor,
    )))
}

fn html_route(method: &Method, path: &str) -> bool {
    if method != Method::GET {
        return false;
    }
    // Login and registration always issue their own form CSRF cookie.
    if path == "/login" || path == "/register" {
        return false;
    }
    ![
        "/assets/",
        "/api/",
        "/covers/",
        "/sitemaps/",
        "/favicon",
        "/icon-",
        "/apple-touch-icon",
        "/ops/",
    ]
    .iter()
    .any(|prefix| path.starts_with(prefix))
        && ![
            "/healthz",
            "/readyz",
            "/metrics",
            "/robots.txt",
            "/sitemap.xml",
            "/site.webmanifest",
        ]
        .contains(&path)
}

// Only account document routes use the additional author navigation projection.
fn account_navigation_route(path: &str, headers: &HeaderMap) -> bool {
    [
        "/me",
        "/mail",
        "/notifications",
        "/collections",
        "/personal-books",
    ]
    .iter()
    .any(|prefix| {
        path == *prefix
            || path
                .strip_prefix(*prefix)
                .is_some_and(|tail| tail.starts_with('/'))
    }) && !path.contains("/cover/")
        && !path.contains("/assets/")
        && headers
            .get("sec-fetch-dest")
            .is_none_or(|value| value == "document" || value == "iframe")
}

// Only a user-activated same-origin document navigation counts here, not
// background fetches, automatic reloads, prefetch, images or health probes.
fn user_navigation(headers: &HeaderMap) -> bool {
    let value = |name| headers.get(name).and_then(|v| v.to_str().ok());
    matches!(value("sec-fetch-site"), Some("same-origin" | "none"))
        && value("sec-fetch-mode") == Some("navigate")
        && value("sec-fetch-dest") == Some("document")
        && value("sec-fetch-user") == Some("?1")
}

// Only public browsing pages can open the progressive-enhancement dialog.
// Private account, admin and standalone authentication pages keep their CSP.
fn auth_dialog_route(path: &str) -> bool {
    matches!(path, "/" | "/catalog")
        || ["/books/", "/reader/"].into_iter().any(|prefix| {
            path.strip_prefix(prefix)
                .is_some_and(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()))
        })
}

// Bind the script's integrity to the exact bytes served by this executable.
// The hash in the URL also prevents a previously cached version being reused.
pub(crate) fn dialog_integrity() -> &'static str {
    static INTEGRITY: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        let bytes = include_bytes!("../assets/tor-auth-dialog.js");
        format!("sha256-{}", STANDARD.encode(Sha256::digest(bytes)))
    });
    INTEGRITY.as_str()
}

/// Public guest book and paywall documents otherwise use the strict, script-free
/// policy. Allow only the exact SRI-pinned dialog, never general inline scripts,
/// arbitrary same-origin scripts or third-party connections. The caller checks
/// the guest route, HTML content type and successful status before applying it.
fn allow_pinned_dialog(response: &mut Response) {
    let name = "content-security-policy";
    if response.headers().get_all(name).iter().count() != 1 {
        return;
    }
    let Some(policy) = response.headers().get(name).and_then(|v| v.to_str().ok()) else {
        return;
    };
    if !policy.contains("script-src 'none';") || policy.contains("connect-src") {
        return;
    }
    let updated = policy.replacen(
        "script-src 'none';",
        &format!("script-src '{}'; connect-src 'self';", dialog_integrity()),
        1,
    );
    if let Ok(value) = HeaderValue::from_str(&updated) {
        response.headers_mut().insert(name, value);
    }
}

fn search_integrity() -> &'static str {
    static INTEGRITY: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        let bytes = include_bytes!("../assets/tor-appearance.js");
        format!("sha256-{}", STANDARD.encode(Sha256::digest(bytes)))
    });
    INTEGRITY.as_str()
}

// Only / and /catalog may opt into this exact existing browser asset.
// Private account, admin and reader policies are deliberately unchanged.
fn allow_pinned_search(response: &mut Response) {
    let name = "content-security-policy";
    if response.headers().get_all(name).iter().count() != 1 {
        return;
    }
    let Some(policy) = response.headers().get(name).and_then(|v| v.to_str().ok()) else {
        return;
    };
    let updated = if policy.contains("script-src 'none';") && !policy.contains("connect-src") {
        policy.replacen(
            "script-src 'none';",
            &format!("script-src '{}'; connect-src 'self';", search_integrity()),
            1,
        )
    } else {
        let dialog = format!("script-src '{}';", dialog_integrity());
        if !policy.contains(&dialog) || !policy.contains("connect-src 'self';") {
            return;
        }
        policy.replacen(
            &dialog,
            &format!(
                "script-src '{}' '{}';",
                dialog_integrity(),
                search_integrity()
            ),
            1,
        )
    };
    if let Ok(value) = HeaderValue::from_str(&updated) {
        response.headers_mut().insert(name, value);
    }
}

// Read-only administrative reports must neither issue CSRF cookies nor expose
// a preexisting CSRF token in HTML. Logout remains available from /me.
fn may_issue_header_csrf(path: &str) -> bool {
    path != "/odmen" && !path.starts_with("/odmen/")
}

/// Make a freshly minted CSRF cookie visible to both the header and the
/// downstream page form. Mutating routes never pass through this GET-only helper.
fn install_page_csrf(headers: &mut HeaderMap, name: &str, token: &str) -> Result<(), StatusCode> {
    let mut cookies = Vec::new();
    for value in headers.get_all(header::COOKIE) {
        let value = value.to_str().map_err(|_| StatusCode::BAD_REQUEST)?;
        for item in value.split(';') {
            let item = item.trim();
            if item.is_empty()
                || item
                    .split_once('=')
                    .is_some_and(|(key, _)| key.trim() == name)
            {
                continue;
            }
            cookies.push(item);
        }
    }
    cookies.push(token);
    // Preserve the original cookies; replace only the invalid/missing CSRF pair.
    let mut pairs = cookies[..cookies.len() - 1].join("; ");
    if !pairs.is_empty() {
        pairs.push_str("; ");
    }
    pairs.push_str(name);
    pairs.push('=');
    pairs.push_str(token);
    let value = HeaderValue::from_str(&pairs).map_err(|_| StatusCode::BAD_REQUEST)?;
    headers.insert(header::COOKIE, value);
    Ok(())
}

async fn with_visitor(
    State(state): State<NavigationState>,
    mut request: Request,
    next: Next,
) -> Response {
    if !html_route(request.method(), request.uri().path()) {
        return next.run(request).await;
    }

    let session = state.cookies.session_token(request.headers());
    let renewal_navigation = may_issue_header_csrf(request.uri().path())
        && state.cookies.same_origin(request.headers())
        && user_navigation(request.headers());
    let profile = if let Some(token) = session.as_deref() {
        state
            .accounts
            .active_session_header_with_permissions(&session_token_digest(token))
            .await
            .ok()
            .flatten()
    } else {
        None
    };
    let authenticated = profile.is_some();
    let administrator = profile.as_ref().is_some_and(|(_, _, role, _)| *role);
    let can_create_books = profile.as_ref().is_some_and(|(_, _, _, allowed)| *allowed);
    let can_manage_layers = if crate::auth::layer_management_enabled()
        && account_navigation_route(request.uri().path(), request.headers())
        && let Some(actor) = profile
            .as_ref()
            .and_then(|(id, _, _, _)| tor_contracts::paid_delivery::PositiveId::new(*id).ok())
    {
        let service = tor_commerce::services::layers::LayerService::new(
            tor_commerce::repositories::layers::PgLayers::new(state.accounts.pool().clone()),
        );
        service.can_manage_layers(actor).await.unwrap_or(false)
    } else {
        false
    };
    let account_sections = if account_navigation_route(request.uri().path(), request.headers())
        && let Some((actor, _, _, _)) = profile.as_ref()
    {
        account_sections::load(&state.accounts, *actor, can_create_books || administrator).await
    } else {
        AccountSections::default()
    };
    // Only a verified session may receive a working logout form.
    let (csrf, csrf_cookies) = if authenticated {
        if may_issue_header_csrf(request.uri().path()) {
            let (token, cookies) = state.cookies.csrf_for_page(request.headers());
            if !cookies.is_empty()
                && let Err(status) =
                    install_page_csrf(request.headers_mut(), state.cookies.csrf_name(), &token)
            {
                return Response::builder()
                    .status(status)
                    .body(axum::body::Body::empty())
                    .expect("valid status");
            }
            (Some(token), cookies)
        } else {
            // Admin report views stay token-free even when the browser already
            // has a CSRF cookie. Logout remains reachable from /me.
            (None, Vec::new())
        }
    } else {
        (None, Vec::new())
    };
    let auth_dialog = !authenticated && auth_dialog_route(request.uri().path());
    let search_enabled = matches!(request.uri().path(), "/" | "/catalog");
    // Aggregate administrator reports must remain identity-free, including
    // the header. Authentication is still verified independently.
    let header_profile = profile.filter(|_| may_issue_header_csrf(request.uri().path()));
    let search_scope = header_profile.as_ref().map(|(id, _, _, _)| {
        // This is a browser-local storage namespace, never an auth credential.
        STANDARD.encode(Sha256::digest(format!("tor-search-history-v1:{id}")))
    });
    let visitor = Visitor {
        authenticated,
        administrator,
        can_create_books,
        can_manage_layers,
        account_sections,
        display_name: header_profile.map(|(_, name, _, _)| name),
        search_scope,
        search_enabled,
        csrf,
        auth_dialog,
    };
    let mut response = VISITOR.scope(visitor, next.run(request)).await;
    let is_html = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/html"));
    if is_html {
        if auth_dialog && response.status() == StatusCode::OK {
            allow_pinned_dialog(&mut response);
        }
        if search_enabled && response.status() == StatusCode::OK {
            allow_pinned_search(&mut response);
        }
        // Personalized pages must never be shared through a public HTML cache.
        response
            .headers_mut()
            .append(header::VARY, HeaderValue::from_static("Cookie"));
        if authenticated
            || (session.is_some() && !response.headers().contains_key(header::CACHE_CONTROL))
        {
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        }
        for cookie in csrf_cookies {
            if let Ok(mut value) = HeaderValue::from_str(&cookie) {
                value.set_sensitive(true);
                response.headers_mut().append(header::SET_COOKIE, value);
            }
        }
    }
    // Keep administrative report responses cookie-free. Do not replace an
    // explicit login/logout/rotation cookie from the handler.
    if is_html
        && response.status() == StatusCode::OK
        && authenticated
        && renewal_navigation
        && let Some(token) = session.as_deref()
    {
        let prefix = format!("{}=", state.cookies.session_name());
        let already_set = response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .any(|v| v.to_str().is_ok_and(|v| v.starts_with(&prefix)));
        if !already_set
            && let Some(cookie) = state.cookies.activity_cookie(&state.accounts, token).await
            && let Ok(mut value) = HeaderValue::from_str(&cookie)
        {
            value.set_sensitive(true);
            response.headers_mut().append(header::SET_COOKIE, value);
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        }
    }
    response
}

/// Only after handler authorization. Keep an existing session-aware header,
/// otherwise use a neutral menu just for this render (no roles or new CSRF).
pub(crate) fn with_verified_header<T>(render: impl FnOnce() -> T) -> T {
    if VISITOR.try_with(|v| v.authenticated).unwrap_or(false) {
        return render();
    }
    let visitor = Visitor {
        authenticated: true,
        ..Visitor::default()
    };
    VISITOR.sync_scope(visitor, render)
}

/// Public/demo renders have no verified session context and always show guest links.
pub(crate) fn render(html: String) -> String {
    let visitor = VISITOR.try_with(Clone::clone).unwrap_or_default();
    render_for(html, &visitor)
}

/// Only presentation; protected endpoints and PostgreSQL independently authorize.
pub(crate) fn can_create_books() -> bool {
    VISITOR
        .try_with(|visitor| {
            visitor.authenticated && (visitor.administrator || visitor.can_create_books)
        })
        .unwrap_or(false)
}

/// Navigation visibility is not an entitlement to a Layer route.
pub(crate) fn can_manage_layers() -> bool {
    VISITOR
        .try_with(|visitor| visitor.authenticated && visitor.can_manage_layers)
        .unwrap_or(false)
}

/// Presentation only; failure to load a capability does not grant it.
pub(crate) fn account_sections() -> AccountSections {
    VISITOR
        .try_with(|visitor| {
            if visitor.authenticated {
                visitor.account_sections
            } else {
                AccountSections::default()
            }
        })
        .unwrap_or_default()
}

// The normal template has one occurrence of each marker. Preserve the
// original nonoverlapping replacement for repeated occurrences.
fn replace_marker(html: &mut String, marker: &str, replacement: &str) {
    let Some(start) = html.find(marker) else {
        return;
    };
    let end = start + marker.len();
    if html[end..].contains(marker) {
        *html = html.replace(marker, replacement);
    } else {
        html.replace_range(start..end, replacement);
    }
}

fn render_for(mut html: String, visitor: &Visitor) -> String {
    let book_header = html.contains("book-detail-page book-detail-v14");
    let (mobile, desktop, member_nav) = if visitor.authenticated {
        let display_name = visitor.display_name.as_deref().unwrap_or("Кабинет");
        let name = crate::pages::escape_html(display_name);
        let initial = display_name
            .chars()
            .next()
            .unwrap_or('К')
            .to_uppercase()
            .collect::<String>();
        let initial = crate::pages::escape_html(&initial);
        let (mobile_create, menu_create) = if visitor.administrator || visitor.can_create_books {
            (
                r#"<a class="site-mobile-nav__link site-mobile-nav__link--create" href="/me/books/new">Создать книгу</a>"#,
                r#"<a class="site-account-menu__item" href="/me/books/new">Создать книгу</a>"#,
            )
        } else {
            ("", "")
        };
        let (mobile_admin, desktop_admin) = if visitor.administrator {
            (
                r#"<a class="site-mobile-nav__link" href="/odmen">Администрирование</a>"#,
                r#"<div class="site-account-menu__group"><a class="site-account-menu__item" href="/odmen">Администрирование</a></div>"#,
            )
        } else {
            ("", "")
        };
        let (mobile_logout, desktop_logout) = visitor
            .csrf
            .as_deref()
            .map(crate::pages::escape_html)
            .map(|csrf| {
                (
                    format!(
                        r#"<form class="site-header__logout" method="post" action="/logout">
<input type="hidden" name="csrf_token" value="{csrf}">
<button class="site-mobile-nav__link" type="submit">Выйти</button>
</form>"#
                    ),
                    format!(
                        r#"<form class="site-header__logout" method="post" action="/logout">
<input type="hidden" name="csrf_token" value="{csrf}">
<button class="site-account-menu__item" type="submit">Выйти</button>
</form>"#
                    ),
                )
            })
            .unwrap_or_default();
        (
            format!(
                r#"<a class="site-mobile-nav__link" href="/me/library">Библиотека</a>
{mobile_create}
<a class="site-mobile-nav__link" href="/me">Кабинет</a>
<a class="site-mobile-nav__link" href="/me/books">Мои книги</a>
{mobile_admin}
{mobile_logout}"#
            ),
            {
                let account_class = if book_header {
                    "site-account-menu book-v14-account"
                } else {
                    "site-account-menu"
                };
                format!(
                    r#"<div class="{account_class}">
<button class="button button--small site-header__profile site-account-menu__trigger" type="button" popovertarget="tor-account-menu" title="{name}" aria-label="Меню аккаунта"><span class="site-header__avatar" aria-hidden="true">{initial}</span><span class="site-header__profile-name">{name}</span></button>
<a class="button button--small site-account-menu__fallback" href="/me">Кабинет</a>
<nav class="site-account-menu__panel" id="tor-account-menu" popover="auto" aria-label="Меню аккаунта">
<div class="site-account-menu__group">
<a class="site-account-menu__item" href="/me">Кабинет</a>
<a class="site-account-menu__item" href="/me/library">Библиотека</a>
<a class="site-account-menu__item" href="/me/library?view=saved">Закладки</a>
<a class="site-account-menu__item" href="/me/library?view=purchased">Приобретения</a>
<a class="site-account-menu__item" href="/me/creators">Подписки на авторов</a>
<a class="site-account-menu__item" href="/notifications">Уведомления</a>
</div>
<div class="site-account-menu__group">
<a class="site-account-menu__item" href="/me/books">Мои книги</a>
{menu_create}
<a class="site-account-menu__item" href="/me/stats/continuations">Статистика</a>
</div>
<div class="site-account-menu__group">
<a class="site-account-menu__item" href="/me/settings">Настройки профиля</a>
<a class="site-account-menu__item" href="/support">Поддержка</a>
</div>
{desktop_admin}
{desktop_logout}
</nav>
</div>"#
                )
            },
            if visitor.administrator || visitor.can_create_books {
                r#"<a class="site-nav__link" href="/me/library">Библиотека</a>
<a class="button button--small site-nav__create" href="/me/books/new">Создать книгу</a>"#
            } else {
                r#"<a class="site-nav__link" href="/me/library">Библиотека</a>"#
            },
        )
    } else {
        (
            r#"<a class="site-mobile-nav__link" href="/login">Войти</a>"#.to_owned(),
            r#"<a class="button button--small site-header__login" href="/login">Войти</a>"#
                .to_owned(),
            "",
        )
    };
    let dialog = if visitor.auth_dialog && !visitor.authenticated {
        include_str!("../templates/auth_dialog.html")
            .replace("<!--AUTH_DIALOG_INTEGRITY-->", dialog_integrity())
    } else {
        String::new()
    };
    replace_marker(&mut html, "<!--HEADER_MOBILE_AUTH-->", &mobile);
    // The book shell uses the same account menu without duplicating member
    // links in the primary navigation or changing the native search track.
    let member_nav = if book_header { "" } else { member_nav };
    replace_marker(&mut html, "<!--HEADER_DESKTOP_MEMBER_NAV-->", member_nav);
    replace_marker(&mut html, "<!--HEADER_DESKTOP_AUTH-->", &desktop);
    replace_marker(&mut html, "<!--HEADER_AUTH_DIALOG-->", &dialog);
    replace_marker(
        &mut html,
        "<!--HEADER_SEARCH_SCOPE-->",
        visitor.search_scope.as_deref().unwrap_or(""),
    );
    if visitor.search_enabled {
        replace_marker(
            &mut html,
            r#"<script src="/assets/appearance.js"></script>"#,
            &format!(
                r#"<script src="/assets/appearance.js?v={0}" integrity="{0}"></script>"#,
                search_integrity()
            ),
        );
    }
    html
}

#[cfg(test)]
mod tests;
