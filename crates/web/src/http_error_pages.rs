//! ERROR-CORE: presentation only, after the existing route and access checks.
//! Never read the response body, query a repository, replay a write or change
//! an HTTP status. Existing HTML, API, asset and protected operator replies win.
use crate::{auth, auth_cookies, observability::TraceId, pages};
use axum::{
    body::Body,
    extract::{MatchedPath, Request},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri},
    middleware::Next,
    response::Response,
};

fn accepts_html(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::ACCEPT)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|range| {
            let mut fields = range.split(';');
            if !fields
                .next()
                .is_some_and(|media| media.trim().eq_ignore_ascii_case("text/html"))
            {
                return false;
            }
            !fields.any(|field| {
                field.trim().split_once('=').is_some_and(|(key, value)| {
                    key.trim().eq_ignore_ascii_case("q")
                        && !value
                            .trim()
                            .parse::<f32>()
                            .is_ok_and(|q| q > 0.0 && q <= 1.0)
                })
            })
        })
}

fn non_document(request: &Request) -> bool {
    let path = request.uri().path();
    if [
        "/api",
        "/assets",
        "/covers",
        "/static",
        "/sitemaps",
        "/ops",
        // Refund authorization and action handlers have status-only private replies.
        "/odmen/finance/refunds",
        "/internal",
        "/_fallback",
        "/_tor-fallback",
        "/__bp_honeypot",
    ]
    .iter()
    .any(|prefix| {
        path == *prefix
            || path
                .strip_prefix(*prefix)
                .is_some_and(|rest| rest.starts_with('/'))
    }) || matches!(path, "/healthz" | "/readyz" | "/metrics")
        || path
            .rsplit('/')
            .next()
            .is_some_and(|name| name.contains('.'))
    {
        return true;
    }

    // Data and image endpoints that intentionally live under a UI prefix.
    let template = request
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str)
        .unwrap_or(path);
    matches!(
        template,
        "/support/messages"
            | "/support/widget"
            | "/me/books/title-suggestions"
            | "/me/books/metadata-preview"
            | "/mail/{id}/messages"
            | "/mail/groups/{id}/messages"
            | "/odmen/support/{id}/messages"
            | "/books/{id}/room/messages"
            | "/layers/{layer_id}/cover/{variant}"
            | "/me/layers/{layer_id}/cover/{mode}"
            | "/moderation/covers/{id}/preview"
            | "/moderation/layers/covers/{id}/preview"
    ) || path.contains("/chapters/import-jobs/")
        || path.ends_with("/messages")
        || path.contains("/cover/")
}

fn document_request(request: &Request) -> bool {
    let headers = request.headers();
    let method = request.method();
    (method == Method::GET || method == Method::HEAD || method == Method::POST)
        && accepts_html(headers)
        && !non_document(request)
        && headers
            .get("sec-fetch-dest")
            .is_none_or(|value| value == "document")
        && headers
            .get("sec-fetch-mode")
            .is_none_or(|value| value == "navigate")
        && ![
            "x-tor-auth-dialog",
            "x-requested-with",
            "hx-request",
            "range",
        ]
        .iter()
        .any(|name| headers.contains_key(*name))
}

fn needs_page(response: &Response) -> bool {
    let status = response.status();
    let headers = response.headers();
    (status.is_client_error() || status.is_server_error())
        && headers.get(header::CONTENT_TYPE).is_none_or(|value| {
            value.to_str().is_ok_and(|text| {
                text.split(';')
                    .next()
                    .is_some_and(|media| media.trim().eq_ignore_ascii_case("text/plain"))
            })
        })
        && !headers.contains_key(header::CONTENT_ENCODING)
        && !headers.contains_key(header::CONTENT_DISPOSITION)
        && !headers.contains_key(header::CONTENT_RANGE)
}

fn copy(status: StatusCode, path: &str) -> (&'static str, &'static str) {
    match status.as_u16() {
        400 => (
            "Некорректный запрос",
            "Проверьте ссылку или введённые данные и попробуйте снова.",
        ),
        401 => (
            "Требуется вход",
            "Войдите в учётную запись. Если сессия завершилась, авторизуйтесь повторно.",
        ),
        403 => (
            "Доступ ограничен",
            "У вас нет доступа к этой странице или действию.",
        ),
        404 if path.starts_with("/reader/") || path.starts_with("/read/") => (
            "Глава не найдена",
            "Возможно, глава была удалена, скрыта или ссылка устарела.",
        ),
        404 => (
            "Страница не найдена",
            "Возможно, страница была удалена, скрыта или ссылка устарела.",
        ),
        405 => (
            "Действие недоступно",
            "Откройте нужную страницу и воспользуйтесь её элементами управления.",
        ),
        408 => (
            "Время ожидания истекло",
            "Попробуйте открыть страницу позже.",
        ),
        409 => (
            "Данные изменились",
            "Обновите страницу с формой и проверьте актуальные данные перед повтором.",
        ),
        410 => ("Страница недоступна", "Эта ссылка больше не действует."),
        413 => (
            "Слишком большой файл или запрос",
            "Уменьшите размер данных и отправьте их заново через форму.",
        ),
        414 => ("Ссылка слишком длинная", "Откройте страницу через каталог."),
        415 | 422 => (
            "Не удалось обработать данные",
            "Проверьте формат и содержимое полей формы.",
        ),
        429 => (
            "Слишком много запросов",
            "Подождите немного, прежде чем повторить действие.",
        ),
        431 => (
            "Запрос слишком большой",
            "Попробуйте открыть страницу заново или обратиться в поддержку.",
        ),
        500 => (
            "Внутренняя ошибка",
            "Не удалось завершить запрос. Попробуйте позже.",
        ),
        502..=504 => (
            "Сервис временно недоступен",
            "Один из сервисов не отвечает. Попробуйте открыть страницу позже.",
        ),
        _ if status.is_server_error() => (
            "Сервис временно недоступен",
            "Попробуйте открыть страницу позже.",
        ),
        _ => (
            "Страница недоступна",
            "Проверьте ссылку или обратитесь в поддержку.",
        ),
    }
}

fn action(status: StatusCode, uri: &Uri, read_only: bool) -> String {
    if status == StatusCode::UNAUTHORIZED {
        // Use the existing exact return-target policy. Never retain a query,
        // external address, action URL or the submitted POST data.
        let href = if read_only {
            auth::auth_return_target(Some(uri.path()))
                .map_or_else(|| "/login".to_owned(), |path| format!("/login?next={path}"))
        } else {
            "/login".to_owned()
        };
        return format!(r#"<a class="not-found-card__button" href="{href}">Войти</a>"#);
    }
    if read_only && (status.is_server_error() || status == StatusCode::REQUEST_TIMEOUT) {
        return r#"<a class="not-found-card__button" href="">Попробовать ещё раз</a>"#.to_owned();
    }
    String::new()
}

fn page(status: StatusCode, uri: &Uri, read_only: bool, trace: Option<TraceId>) -> String {
    let (heading, message) = copy(status, uri.path());
    let request_id = trace.map_or_else(String::new, |id| {
        format!(
            r#"<p class="not-found-card__request">Код запроса: <code>{:032x}</code></p>"#,
            id.0
        )
    });
    let body = include_str!("../templates/book_error.html")
        .replace("<!--ERROR_CODE-->", &status.as_u16().to_string())
        .replace("<!--ERROR_HEADING-->", heading)
        .replace("<!--ERROR_MESSAGE-->", message)
        .replace("<!--RETRY_ACTION-->", &action(status, uri, read_only))
        .replace("<!--BOOK_PROMOS-->", "")
        .replace("<!--ERROR_REQUEST_ID-->", &request_id);
    pages::layout(heading, message, &body).0
}

pub(crate) async fn render_errors(request: Request, next: Next) -> Response {
    if !document_request(&request) {
        return next.run(request).await;
    }
    let method = request.method().clone();
    let uri = request.uri().clone();
    let trace = request.extensions().get::<TraceId>().copied();
    let theme = pages::site_theme::cookie_theme(request.headers());
    let mut response = next.run(request).await;
    if !needs_page(&response) {
        return response;
    }

    let status = response.status();
    let mut html = page(status, &uri, method != Method::POST, trace);
    if let Some(theme) = theme {
        pages::site_theme::apply(&mut html, theme);
    }
    let size = html.len();
    *response.body_mut() = if method == Method::HEAD {
        Body::empty()
    } else {
        Body::from(html)
    };

    // Retain every original protocol header and extension except metadata
    // describing the replaced representation. Never weaken a supplied CSP.
    let safe = auth_cookies::private_response(status, &[]);
    let headers = response.headers_mut();
    for (name, value) in safe.headers() {
        headers.entry(name.clone()).or_insert_with(|| value.clone());
    }
    for name in [
        header::ETAG,
        header::LAST_MODIFIED,
        header::ACCEPT_RANGES,
        header::CONTENT_LANGUAGE,
    ] {
        headers.remove(name);
    }
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    headers.insert(
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&size.to_string()).expect("numeric HTML length"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    headers.append(
        header::VARY,
        HeaderValue::from_static("Accept, Sec-Fetch-Dest, Sec-Fetch-Mode, Cookie"),
    );
    if status == StatusCode::SERVICE_UNAVAILABLE {
        headers
            .entry(header::RETRY_AFTER)
            .or_insert(HeaderValue::from_static("30"));
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::to_bytes, response::IntoResponse, routing::get, Router};
    use tower::ServiceExt;

    fn browser(path: &str) -> Request {
        axum::http::Request::builder()
            .uri(path)
            .header(header::ACCEPT, "text/html,application/xhtml+xml")
            .header("sec-fetch-dest", "document")
            .header("sec-fetch-mode", "navigate")
            .body(Body::empty())
            .unwrap()
    }

    async fn html(response: Response) -> String {
        let bytes = to_bytes(response.into_body(), 128 * 1024).await.unwrap();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    #[tokio::test]
    async fn every_error_status_has_the_shared_page_and_real_trace() {
        for code in [
            400, 401, 403, 404, 405, 408, 409, 410, 413, 414, 415, 422, 429, 431, 500, 502, 503,
            504,
        ] {
            let status = StatusCode::from_u16(code).unwrap();
            let app = crate::ril::instrument(
                Router::new().route("/failure", get(move || async move { status })),
            );
            let mut request = browser("/failure?secret=DO-NOT-REFLECT");
            request.headers_mut().insert(
                header::COOKIE,
                HeaderValue::from_static("tor-ui-theme-v1=dark"),
            );
            request.headers_mut().insert(
                "x-request-id",
                HeaderValue::from_static("CLIENT-CANNOT-CHOOSE"),
            );
            let response = app.oneshot(request).await.unwrap();
            assert_eq!(response.status(), status);
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            assert_eq!(response.headers()["x-robots-tag"], "noindex, nofollow");
            let trace = response.headers()["x-request-id"]
                .to_str()
                .unwrap()
                .to_owned();
            let body = html(response).await;
            assert!(body.contains(&format!(">{code}</p>")));
            assert!(body.contains("not-found-card"));
            assert!(body.contains("data-tor-theme=\"dark\""));
            assert!(body.contains(&format!("<code>{trace}</code>")));
            assert!(body.contains("href=\"/support\""));
            assert!(!body.contains("DO-NOT-REFLECT"));
            assert!(!body.contains("CLIENT-CANNOT-CHOOSE"));
        }
    }

    #[tokio::test]
    async fn fallback_and_non_document_contracts_are_distinct() {
        let app = crate::ril::instrument(
            Router::new()
                .route("/api/v1/test", get(|| async { StatusCode::NOT_FOUND }))
                .route("/ops/test", get(|| async { StatusCode::UNAUTHORIZED }))
                .route("/support/messages", get(|| async { StatusCode::FORBIDDEN }))
                .route(
                    "/odmen/finance/refunds",
                    get(|| async { auth_cookies::private_response(StatusCode::FORBIDDEN, &[]) }),
                )
                .route(
                    "/special",
                    get(|| async { (StatusCode::CONFLICT, axum::response::Html("existing form")) }),
                )
                .route(
                    "/typed",
                    get(|| async { (StatusCode::SERVICE_UNAVAILABLE, axum::Json("typed")) }),
                ),
        );
        for path in [
            "/api/v1/test",
            "/ops/test",
            "/support/messages",
            "/assets/missing.js",
        ] {
            let response = app.clone().oneshot(browser(path)).await.unwrap();
            assert!(response.status().is_client_error());
            assert!(html(response).await.is_empty());
        }
        let denied = app
            .clone()
            .oneshot(browser("/odmen/finance/refunds"))
            .await
            .unwrap();
        assert_eq!(denied.status(), StatusCode::FORBIDDEN);
        assert_eq!(denied.headers()[header::CACHE_CONTROL], "no-store");
        assert!(html(denied).await.is_empty());
        let response = app.clone().oneshot(browser("/special")).await.unwrap();
        assert_eq!(html(response).await, "existing form");
        let response = app.clone().oneshot(browser("/typed")).await.unwrap();
        assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
        let response = app.clone().oneshot(browser("/missing")).await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert!(html(response).await.contains("not-found-card"));
        for (name, value) in [
            ("accept", "application/json"),
            ("accept", "text/html;q=0"),
            ("sec-fetch-dest", "empty"),
            ("x-tor-auth-dialog", "1"),
        ] {
            let mut request = browser("/missing");
            request
                .headers_mut()
                .insert(name, HeaderValue::from_static(value));
            let response = app.clone().oneshot(request).await.unwrap();
            assert!(html(response).await.is_empty());
        }
    }

    #[tokio::test]
    async fn protocol_headers_and_safe_login_return_are_preserved() {
        let app = crate::ril::instrument(Router::new().route(
            "/reader/{id}",
            get(|| async {
                let mut response = StatusCode::UNAUTHORIZED.into_response();
                response.headers_mut().insert(
                    header::WWW_AUTHENTICATE,
                    HeaderValue::from_static("Session"),
                );
                response
            }),
        ));
        let response = app
            .clone()
            .oneshot(browser("/reader/42?token=SECRET"))
            .await
            .unwrap();
        assert_eq!(response.headers()[header::WWW_AUTHENTICATE], "Session");
        let body = html(response).await;
        assert!(body.contains("/login?next=/reader/42"));
        assert!(!body.contains("SECRET"));
        let mut head = browser("/reader/42");
        *head.method_mut() = Method::HEAD;
        let response = app.oneshot(head).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert!(html(response).await.is_empty());

        let uri = "/reader/42".parse().unwrap();
        assert!(!action(StatusCode::UNAUTHORIZED, &uri, false).contains("next="));
        assert!(action(StatusCode::SERVICE_UNAVAILABLE, &uri, false).is_empty());
    }
}
