//! A-09 / I-12. Bound work before the first DB call. Existing handlers remain
//! solely responsible for identity, revocation, CSRF and content access.
use crate::{auth::login_limiter::verified_client_ip, auth_cookies::CookiePolicy};
use axum::{
    body::Body,
    extract::{ConnectInfo, MatchedPath, State},
    http::{header, Method, Request, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    Router,
};
use std::net::SocketAddr;
use tor_accounts::services::{
    admission::{Admission, Refusal, Work},
    security::session_token_digest,
};

mod counters;
pub(crate) use counters::append_metrics;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Off,
    Observe,
    Enforce,
}

impl Mode {
    fn parse(value: &str) -> Result<Self, &'static str> {
        match value {
            "off" => Ok(Self::Off),
            "observe" => Ok(Self::Observe),
            "enforce" => Ok(Self::Enforce),
            _ => Err("Invalid TOR_ADMISSION_MODE"),
        }
    }
}

#[derive(Clone, Default)]
pub struct Gate(Admission);

#[derive(Clone)]
struct Runtime {
    gate: Gate,
    mode: Mode,
    cookies: CookiePolicy,
}

impl Gate {
    pub fn attach(&self, router: Router, mode: Mode, secure: bool) -> Router {
        if mode == Mode::Off {
            return router;
        }
        let state = Runtime {
            gate: self.clone(),
            mode,
            cookies: CookiePolicy {
                secure,
                origin: String::new(),
            },
        };
        router.layer(middleware::from_fn_with_state(state, handle))
    }
}

pub fn from_environment(
    router: Router,
    backgrounds: &mut crate::flow_runtime::Backgrounds,
) -> Result<Router, &'static str> {
    let mode = match std::env::var("TOR_ADMISSION_MODE") {
        Ok(value) => Mode::parse(&value)?,
        Err(std::env::VarError::NotPresent) => Mode::Off,
        Err(_) => return Err("Invalid TOR_ADMISSION_MODE"),
    };
    counters::set_startup_mode(mode);
    if mode == Mode::Observe {
        backgrounds.extend([tokio::spawn(counters::report_windows())]);
    }
    let secure = std::env::var("TOR_PUBLIC_ORIGIN").is_ok_and(|s| s.starts_with("https://"));
    Ok(Gate::default().attach(router, mode, secure))
}

pub(crate) use tor_accounts::services::admission::{forget_account, verified};

enum Route {
    Protected(Work),
    Session,
    Bypass,
}

fn classify(method: &Method, template: &str) -> Route {
    use Route::{Bypass, Protected, Session};
    match *method {
        Method::GET | Method::HEAD => match template {
            "/"
            | "/catalog"
            | "/books/{id}"
            | "/api/v1/books"
            | "/api/v1/search/books"
            | "/api/v1/search/suggestions"
            | "/api/v1/books/{id}/toc"
            | "/api/v1/books/{id}/toc/window" => Protected(Work::Browse),
            "/me/library"
            | "/me/purchases"
            | "/reader/{id}"
            | "/read/{id}"
            | "/read/paid/{chapter_id}"
            | "/read/layer/{chapter_id}"
            | "/read/layer/free/{id}"
            | "/api/v1/me/library"
            | "/api/v1/chapters/{id}/free-grant"
            | "/api/v1/chapters/{id}/free-cipher-grant"
            | "/api/v1/chapters/{id}/free-assets/{asset}"
            | "/api/v1/chapters/{id}/free-source"
            | "/api/v1/chapters/{id}/free-pack-source"
            | "/api/v1/chapters/{id}/free-source-plan"
            | "/api/v1/reader/chapters/{chapter_id}/toc/window"
            | "/api/v1/reader/layer/{chapter_id}/toc/window" => Protected(Work::Read),
            "/me/security/sessions" => Session,
            _ => Bypass,
        },
        Method::POST => match template {
            "/login" | "/register" | "/logout" | "/me/security/sessions" => Session,
            "/api/v1/reader/chapters/{chapter_id}/delivery-grants"
            | "/api/v1/reader/chapters/{chapter_id}/assets/{object_id}/delivery-grants"
            | "/api/v1/reader/layer/free/{id}/grant"
            | "/api/v1/reader/layer/free/{id}/assets/{version}/{asset}" => Protected(Work::Read),
            _ => Bypass,
        },
        _ => Bypass,
    }
}

async fn handle(State(state): State<Runtime>, request: Request<Body>, next: Next) -> Response {
    let Some(path) = request.extensions().get::<MatchedPath>() else {
        return next.run(request).await;
    };
    let route = classify(request.method(), path.as_str());
    if matches!(route, Route::Bypass) {
        return next.run(request).await;
    }
    let network = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .and_then(|peer| verified_client_ip(peer.0.ip(), request.headers()));
    let gate = &state.gate.0;
    let Route::Protected(work) = route else {
        return gate.scope(network, next.run(request)).await;
    };
    let digest = state
        .cookies
        .session_token(request.headers())
        .map(|token| session_token_digest(&token));
    let (level, decision) = gate.enter(work, digest.as_ref(), network);
    counters::record(level, decision.as_ref().err().copied(), state.mode);
    // Keep the permit until the handler finishes, including every early return.
    let _permit = match decision {
        Ok(permit) => Some(permit),
        Err(_) if state.mode == Mode::Observe => None,
        Err(reason) => {
            let status = match reason {
                Refusal::Account => StatusCode::TOO_MANY_REQUESTS,
                Refusal::Capacity => StatusCode::SERVICE_UNAVAILABLE,
            };
            return (
                status,
                [
                    (header::CACHE_CONTROL, "no-store"),
                    (header::RETRY_AFTER, "1"),
                ],
            )
                .into_response();
        }
    };
    gate.scope(network, next.run(request)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::{get, post};
    use tower::ServiceExt;

    fn app(gate: &Gate, mode: Mode) -> Router {
        let router = Router::new()
            .route("/reader/{id}", get(|| async { StatusCode::OK }))
            .route("/healthz", get(|| async { StatusCode::OK }))
            .route("/logout", post(|| async { StatusCode::SEE_OTHER }))
            .route(
                "/read/paid/{chapter_id}",
                get(|| async { StatusCode::UNAUTHORIZED }),
            );
        gate.attach(router, mode, true)
    }

    async fn send(app: &Router, path: &str, cookie: &str) -> Response {
        let request = Request::builder()
            .uri(path)
            .header(header::COOKIE, cookie)
            .header("x-real-ip", "192.0.2.1")
            .header("x-forwarded-for", "192.0.2.1")
            .header("user-agent", "Googlebot")
            .body(Body::empty())
            .unwrap();
        app.clone().oneshot(request).await.unwrap()
    }

    #[tokio::test]
    async fn saturation_preserves_confirmed_readers_without_bypassing_live_access_checks() {
        let gate = Gate::default();
        let token = "s".repeat(43);
        let digest = session_token_digest(&token);
        let cookie = format!("__Host-tor-session={token}");
        gate.0.verified(digest, Some(99), None);
        let held: Vec<_> = (0..12)
            .map(|_| gate.0.enter(Work::Browse, None, None).1.unwrap())
            .collect();
        let protected = app(&gate, Mode::Enforce);
        for forged in [
            String::new(),
            format!("tor-dev-session={token}"),
            format!("{cookie}; {cookie}"),
            format!("__Host-tor-session={}", "x".repeat(43)),
        ] {
            let denial = send(&protected, "/reader/1", &forged).await;
            assert_eq!(denial.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(denial.headers()[header::RETRY_AFTER], "1");
            assert_eq!(denial.headers()[header::CACHE_CONTROL], "no-store");
        }
        let paid = send(&protected, "/read/paid/1", &cookie).await;
        assert_eq!(paid.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(send(&protected, "/reader/1", &cookie).await.status(), 200);
        assert_eq!(send(&protected, "/healthz", "").await.status(), 200);
        assert_eq!(send(&protected, "/other", "").await.status(), 404);
        for mode in [Mode::Off, Mode::Observe] {
            assert_eq!(send(&app(&gate, mode), "/reader/1", "").await.status(), 200);
        }
        let mut metrics = String::new();
        append_metrics(&mut metrics);
        assert!(metrics.contains("would_limit_capacity"));
        assert!(!metrics.contains(&token));
        assert!(!metrics.contains("192.0.2."));
        drop(held);
        assert_eq!(send(&protected, "/reader/1", "").await.status(), 200);
    }

    #[tokio::test]
    async fn one_account_hits_429_before_capacity_and_invalidation_removes_priority() {
        let gate = Gate::default();
        let token = "a".repeat(43);
        let digest = session_token_digest(&token);
        let cookie = format!("__Host-tor-session={token}");
        gate.0.verified(digest, Some(99), None);
        let held: Vec<_> = (0..4)
            .map(|_| gate.0.enter(Work::Read, Some(&digest), None).1.unwrap())
            .collect();
        let router = app(&gate, Mode::Enforce);
        let denial = send(&router, "/reader/1", &cookie).await;
        assert_eq!(denial.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(denial.headers()[header::RETRY_AFTER], "1");
        gate.0.scope(None, async { verified(digest, None) }).await;
        assert_eq!(send(&router, "/reader/1", &cookie).await.status(), 200);
        drop(held);
    }

    #[test]
    fn explicit_configuration_and_only_reviewed_methods() {
        assert_eq!(Mode::parse("observe"), Ok(Mode::Observe));
        assert_eq!(Mode::parse("enforce"), Ok(Mode::Enforce));
        assert_eq!(Mode::parse("off"), Ok(Mode::Off));
        assert!(Mode::parse("true").is_err());
        assert!(matches!(classify(&Method::POST, "/catalog"), Route::Bypass));
        assert!(matches!(classify(&Method::POST, "/logout"), Route::Session));
        assert!(matches!(
            classify(&Method::GET, "/sitemap.xml"),
            Route::Bypass
        ));
        assert!(matches!(
            classify(
                &Method::POST,
                "/api/v1/reader/chapters/{chapter_id}/delivery-grants"
            ),
            Route::Protected(Work::Read)
        ));
    }
}
