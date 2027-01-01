//! SEC-TRAFFIC: privacy-safe process-local counters for administrators.
//! No IP, UA, path, cookie, user identity or speculative unique-bot counts.
pub(super) mod dashboard;
pub(super) mod errors;

pub(super) async fn overview() -> String {
    dashboard::overview().await
}
use super::AuthState;
use crate::{
    auth_cookies::{deny, private_response},
    pages,
};
use axum::{
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode},
    response::Response,
    routing::get,
    Router,
};
use tor_accounts::services::security::session_token_digest;
use tor_observability::services::{
    auth::{LoginOutcome, LoginSnapshot},
    HttpSummary,
};

pub(super) fn router() -> Router<AuthState> {
    Router::new().route("/odmen/security/traffic", get(page))
}

fn render(traps: (u64, u64, u64), logins: LoginSnapshot, http: HttpSummary) -> String {
    let (login_traps, registration_traps, route_traps) = traps;
    format!(
        r#"<section class="section"><div class="container admin-traffic">
         <h1>Безопасность: активность запросов</h1>
         <p><a href="/odmen/security/traffic?view=vps">Статистика VPS</a> · <a href="/odmen/security/traffic?view=history">История</a> · <a href="/odmen/security/traffic?view=bans">Блокировки</a> · <a href="/odmen/security/traffic?view=errors">Ошибки страниц</a></p>
         <p class="admin-traffic__period">Счётчики текущего процесса TOR. Значения накоплены с момента запуска сервера.</p>
         <section aria-label="HTTP-запросы">
           <h2>HTTP-запросы</h2>
           <dl class="admin-report-metrics">
             <div class="admin-report-metric"><dt>Всего запросов</dt><dd data-traffic-metric="requests">{requests}</dd></div>
             <div class="admin-report-metric"><dt>Ответы 4xx</dt><dd data-traffic-metric="4xx">{client_errors}</dd></div>
             <div class="admin-report-metric"><dt>Ответы 5xx</dt><dd data-traffic-metric="5xx">{server_errors}</dd></div>
             <div class="admin-report-metric"><dt>Медленные (&gt; 1 с)</dt><dd data-traffic-metric="slow">{slow}</dd></div>
           </dl>
         </section>
         <section class="book-section-card admin-traffic__signals">
           <h2>Подозрительные признаки</h2>
           <table><tbody>
           <tr><th scope="row">Запросы к адресам-ловушкам</th><td>{route_traps}</td></tr>
           <tr><th scope="row">Заполненные скрытые поля входа</th><td>{login_traps}</td></tr>
           <tr><th scope="row">Заполненные скрытые поля регистрации</th><td>{registration_traps}</td></tr>
           <tr><th scope="row">Неверные данные при входе</th><td>{invalid}</td></tr>
           <tr><th scope="row">Ограниченные попытки входа</th><td>{limited}</td></tr>
           </tbody></table>
         </section>
         <details class="admin-traffic__note"><summary>Что показывают эти данные</summary>
           <p>Счётчики обнуляются при перезапуске процесса. Это не журнал Nginx, не последние 15 минут, не число уникальных ботов и не доказательство атаки. Для анализа IP, частоты и происхождения запросов необходимы журналы периметра.</p>
         </details>
         </div></section>"#,
        invalid = logins.count(LoginOutcome::InvalidCredentials),
        limited = logins.count(LoginOutcome::RateLimited),
        requests = http.requests,
        client_errors = http.client_errors,
        server_errors = http.server_errors,
        slow = http.slower_than_one_second,
    )
}

async fn page(
    State(state): State<AuthState>,
    headers: HeaderMap,
    axum::extract::RawQuery(query): axum::extract::RawQuery,
) -> Response {
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    let actor = match state.accounts.session_actor(&digest).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    if !actor.administrator {
        return deny(StatusCode::FORBIDDEN);
    }
    let body = if let Some(filter) = errors::filter(query.as_deref().unwrap_or_default()) {
        errors::page(filter).await
    } else if query
        .as_deref()
        .unwrap_or_default()
        .split('&')
        .any(|p| p == "view=bans")
    {
        dashboard::bans::page().await
    } else if query
        .as_deref()
        .unwrap_or_default()
        .split('&')
        .any(|p| p == "view=history")
    {
        dashboard::history::page(dashboard::history::selected(
            query.as_deref().unwrap_or_default(),
        ))
        .await
    } else if query
        .as_deref()
        .unwrap_or_default()
        .split('&')
        .any(|p| p == "view=vps")
    {
        dashboard::page(dashboard::selected(query.as_deref().unwrap_or_default())).await
    } else {
        render(
            super::honeypot::counts(),
            crate::observability::login_summary(),
            crate::observability::http_summary(),
        )
    };
    let mut response = private_response(
        pages::layout(
            "Активность запросов",
            "Безопасность TOR",
            &pages::admin_shell::render("/odmen/security/traffic", &body),
        ),
        &[],
    );
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_reports_measured_signals_not_fabricated_unique_bots() {
        let markup = render(
            (3, 5, 7),
            LoginSnapshot::default(),
            HttpSummary {
                requests: 140,
                client_errors: 11,
                server_errors: 2,
                slower_than_one_second: 9,
            },
        );
        assert!(markup.contains("адресам-ловушкам</th><td>7"));
        assert!(markup.contains("регистрации</th><td>5"));
        assert!(markup.contains("входа</th><td>3"));
        assert!(markup.contains(r#"data-traffic-metric="requests">140</dd>"#));
        assert_eq!(markup.matches("data-traffic-metric=").count(), 4);
        assert_eq!(markup.matches("<td>").count(), 5);
        assert!(markup.contains("Это не журнал Nginx"));
        for forbidden in [
            "<script",
            "secret_access_key",
            "session_token=",
            "real_ip=",
            "User-Agent:",
        ] {
            assert!(!markup.contains(forbidden));
        }
    }
}
