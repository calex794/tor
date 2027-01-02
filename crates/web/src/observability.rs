//! Private Prometheus endpoint and bounded process-local technical counters.
use axum::{
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use std::{
    fmt::Write as _,
    sync::{
        atomic::{AtomicU64, Ordering},
        OnceLock,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tor_observability::{
    domain::{RouteGroup, StatusGroup},
    services::{
        auth::{LoginMetrics, LoginOutcome, LoginSnapshot},
        trace::{RequestTrace, SqlEvidence, TraceBuffer},
        HttpMetrics,
    },
};

#[cfg(unix)]
use tor_observability::services::publisher::TracePublisher;

static METRICS: OnceLock<HttpMetrics> = OnceLock::new();
static LOGIN_METRICS: OnceLock<LoginMetrics> = OnceLock::new();
static TRACES: OnceLock<TraceBuffer> = OnceLock::new();
static TRACE_SEQUENCE: AtomicU64 = AtomicU64::new(1);
static FREE_DIRECT_GRANTS: AtomicU64 = AtomicU64::new(0);
static FREE_CIPHER_GRANTS: AtomicU64 = AtomicU64::new(0);
static PAID_DIRECT_GRANTS: AtomicU64 = AtomicU64::new(0);
static FREE_SOURCE_RESPONSES: AtomicU64 = AtomicU64::new(0);
static PAID_SOURCE_RESPONSES: AtomicU64 = AtomicU64::new(0);

#[cfg(feature = "s3-free")]
pub(crate) fn record_free_direct_grant(encrypted: bool) {
    let count = if encrypted {
        &FREE_CIPHER_GRANTS
    } else {
        &FREE_DIRECT_GRANTS
    };
    count.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_paid_direct_grant() {
    PAID_DIRECT_GRANTS.fetch_add(1, Ordering::Relaxed);
}

#[cfg(feature = "s3-free")]
pub(crate) fn record_free_source_response() {
    FREE_SOURCE_RESPONSES.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn record_paid_source_response() {
    PAID_SOURCE_RESPONSES.fetch_add(1, Ordering::Relaxed);
}

fn append_chapter_delivery_metrics(text: &mut String) {
    text.push_str("# HELP tor_chapter_delivery_responses_total Chapter grant or source responses constructed by TOR; not completed downloads or unique reads.\n# TYPE tor_chapter_delivery_responses_total counter\n");
    for (transport, count) in [
        ("free_direct_grant", &FREE_DIRECT_GRANTS),
        ("free_cipher_grant", &FREE_CIPHER_GRANTS),
        ("paid_direct_grant", &PAID_DIRECT_GRANTS),
        ("free_same_origin", &FREE_SOURCE_RESPONSES),
        ("paid_same_origin", &PAID_SOURCE_RESPONSES),
    ] {
        writeln!(
            text,
            "tor_chapter_delivery_responses_total{{transport=\"{transport}\"}} {}",
            count.load(Ordering::Relaxed)
        )
        .expect("String");
    }
}
#[cfg(unix)]
static PUBLISHER: OnceLock<TracePublisher> = OnceLock::new();

#[cfg(unix)]
fn publisher() -> &'static TracePublisher {
    PUBLISHER.get_or_init(|| {
        let configured = std::env::var_os("TOR_TRACE_STORE_SOCKET").map(std::path::PathBuf::from);
        TracePublisher::new(configured)
    })
}

/// Server-generated technical correlation only; never derived from client input.
#[derive(Clone, Copy)]
pub(crate) struct TraceId(pub(crate) u128);

/// Internal response marker: a new durable job carries this HTTP parent ID.
#[derive(Clone, Copy)]
pub(crate) struct CorrelatedJobEnqueued;

pub(crate) fn new_trace_id() -> TraceId {
    // The upper half of the trace ID intentionally uses the low 64 clock bits.
    let tick = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let sequence = TRACE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    TraceId(((tick as u128) << 64) | u128::from(sequence))
}

fn duration_us(elapsed: Duration) -> u64 {
    u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX)
}

pub(crate) fn finish_trace(
    id: TraceId,
    family: &str,
    status: u16,
    elapsed: Duration,
    sqlx: Option<SqlEvidence>,
    correlated_job: bool,
) -> RequestTrace {
    let trace = RequestTrace {
        trace_id: id.0,
        route: RouteGroup::from_ril_family(family),
        status: StatusGroup::from_http(status),
        duration_us: duration_us(elapsed),
        sqlx,
    };
    let buffer = TRACES.get_or_init(TraceBuffer::default);
    let retained = if correlated_job {
        buffer.record_correlated(trace.clone());
        true
    } else {
        buffer.record(trace.clone())
    };
    #[cfg(unix)]
    if retained {
        let _ = publisher().try_publish(&trace);
    }
    #[cfg(not(unix))]
    let _ = retained;
    trace
}

/// Emit a post-response worker attempt on a bounded non-blocking channel.
pub(crate) fn publish_background_trace(
    trace: &tor_observability::services::trace::background::BackgroundTrace,
) {
    #[cfg(unix)]
    let _ = publisher().try_publish_background(trace);
    #[cfg(not(unix))]
    let _ = trace;
}

/// The operator can inspect these without an HTTP route or user identity.
pub(crate) fn snapshot_traces() -> Vec<RequestTrace> {
    TRACES.get_or_init(TraceBuffer::default).snapshot()
}

/// Operators only: process-local anonymous counters, never request paths.
pub(crate) fn http_summary() -> tor_observability::services::HttpSummary {
    METRICS.get_or_init(HttpMetrics::default).summary()
}

#[cfg(unix)]
pub(crate) fn trace_delivery_counts(
) -> Option<tor_observability::services::publisher::PublisherCounts> {
    PUBLISHER.get().map(TracePublisher::counts)
}

pub(crate) fn record_http(family: &str, status: u16, elapsed: Duration) {
    METRICS.get_or_init(HttpMetrics::default).observe(
        RouteGroup::from_ril_family(family),
        StatusGroup::from_http(status),
        elapsed,
    );
}

/// One low-cost counter per completed login attempt, never a user dimension.
pub(crate) fn record_login_outcome(outcome: LoginOutcome) {
    LOGIN_METRICS
        .get_or_init(LoginMetrics::default)
        .record(outcome);
}

pub(crate) fn login_summary() -> LoginSnapshot {
    LOGIN_METRICS.get_or_init(LoginMetrics::default).snapshot()
}

fn equal_secret(a: &[u8], b: &[u8]) -> bool {
    // Constant work over bounded, validated token sizes.
    if a.len() != b.len() || a.len() < 32 || a.len() > 256 {
        return false;
    }
    let mut difference: u8 = 0;
    for (&left, &right) in a.iter().zip(b) {
        difference |= left ^ right;
    }
    difference == 0
}

fn authorized(headers: &HeaderMap, token: Option<&str>) -> bool {
    let Some(token) = token.filter(|s| s.is_ascii()) else {
        return false;
    };
    let Some(value) = headers.get(header::AUTHORIZATION) else {
        return false;
    };
    let Ok(value) = value.to_str() else {
        return false;
    };
    value
        .strip_prefix("Bearer ")
        .is_some_and(|received| equal_secret(received.as_bytes(), token.as_bytes()))
}

fn collected_metrics(metrics: &HttpMetrics) -> String {
    let mut text = metrics.prometheus();
    crate::admission::append_metrics(&mut text);
    append_chapter_delivery_metrics(&mut text);
    #[cfg(any(feature = "s3-free", feature = "s3-paid"))]
    tor_storage::repositories::chapter_s3_metrics::append_prometheus(&mut text);
    text.push_str(
        &LOGIN_METRICS
            .get_or_init(LoginMetrics::default)
            .prometheus(),
    );
    text.push_str("# HELP tor_auth_observation_dropped_total Private auth diagnostic events discarded (no identity labels).\n");
    text.push_str("# TYPE tor_auth_observation_dropped_total counter\n");
    writeln!(
        text,
        "tor_auth_observation_dropped_total {}",
        crate::auth::auth_observation::dropped_count()
    )
    .expect("String");
    // Counts queue quality, not people or sessions; no user-derived labels.
    // An absent recorder is unknown, never proof of zero audience.
    text.push_str("# HELP tor_flow_observer_active Process-local FLOW recorder initialized.\n");
    text.push_str("# TYPE tor_flow_observer_active gauge\n");
    if let Some((candidates, dropped)) = crate::ril::flow_capture_counters() {
        text.push_str("tor_flow_observer_active 1\n");
        text.push_str("# HELP tor_flow_html_candidates_total Eligible HTML requests offered to FLOW queue; not people.\n");
        text.push_str("# TYPE tor_flow_html_candidates_total counter\n");
        writeln!(text, "tor_flow_html_candidates_total {candidates}").expect("String");
        text.push_str("# HELP tor_flow_html_enqueue_dropped_total Eligible HTML events lost before queue acceptance.\n");
        text.push_str("# TYPE tor_flow_html_enqueue_dropped_total counter\n");
        writeln!(text, "tor_flow_html_enqueue_dropped_total {dropped}").expect("String");
    } else {
        text.push_str("tor_flow_observer_active 0\n");
    }
    let (login_traps, registration_traps, route_traps) = crate::auth::honeypot::counts();
    text.push_str("# HELP tor_auth_honeypot_login_total Filled hidden login forms; no user labels.\n# TYPE tor_auth_honeypot_login_total counter\n");
    writeln!(text, "tor_auth_honeypot_login_total {login_traps}").expect("String");
    text.push_str("# HELP tor_auth_honeypot_register_total Filled hidden registration forms; no user labels.\n# TYPE tor_auth_honeypot_register_total counter\n");
    writeln!(
        text,
        "tor_auth_honeypot_register_total {registration_traps}"
    )
    .expect("String");
    text.push_str("# HELP tor_auth_honeypot_route_total Requests to the decoy route; no path labels.\n# TYPE tor_auth_honeypot_route_total counter\n");
    writeln!(text, "tor_auth_honeypot_route_total {route_traps}").expect("String");
    text.push_str("# HELP tor_security_scanner_rejected_total Requests stopped at the TOR HTTP scanner guard; not unique bots.\n");
    text.push_str("# TYPE tor_security_scanner_rejected_total counter\n");
    writeln!(
        text,
        "tor_security_scanner_rejected_total {}",
        crate::flow_runtime::scanner_guard::rejected_total()
    )
    .expect("String");
    #[cfg(unix)]
    {
        let counts = PUBLISHER
            .get()
            .map(TracePublisher::counts)
            .unwrap_or_default();
        text.push_str(
            "# HELP tor_trace_export_sent_total Successfully acknowledged trace frames.\n\
             # TYPE tor_trace_export_sent_total counter\n",
        );
        writeln!(text, "tor_trace_export_sent_total {}", counts.sent).expect("String");
        text.push_str(
            "# HELP tor_trace_export_failed_total Trace-store socket or database failures.\n\
             # TYPE tor_trace_export_failed_total counter\n",
        );
        writeln!(text, "tor_trace_export_failed_total {}", counts.failed).expect("String");
        text.push_str(
            "# HELP tor_trace_export_dropped_total Queue saturation and invalid frames.\n\
             # TYPE tor_trace_export_dropped_total counter\n",
        );
        writeln!(text, "tor_trace_export_dropped_total {}", counts.dropped).expect("String");
    }
    text
}

fn endpoint(headers: HeaderMap, token: Option<&str>, metrics: &HttpMetrics) -> Response {
    if !authorized(&headers, token) {
        // Identical response for absent config and wrong credential; no secrets echoed.
        return (
            StatusCode::NOT_FOUND,
            [(header::CACHE_CONTROL, "no-store")],
            "",
        )
            .into_response();
    }
    (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8"),
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (
                header::HeaderName::from_static("x-content-type-options"),
                HeaderValue::from_static("nosniff"),
            ),
        ],
        collected_metrics(metrics),
    )
        .into_response()
}

pub(crate) async fn metrics_endpoint(headers: HeaderMap) -> Response {
    let token = std::env::var("TOR_METRICS_TOKEN").ok();
    endpoint(
        headers,
        token.as_deref(),
        METRICS.get_or_init(HttpMetrics::default),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;

    #[test]
    fn duration_conversion_saturates_without_wrapping() {
        assert_eq!(duration_us(Duration::ZERO), 0);
        assert_eq!(duration_us(Duration::from_micros(1)), 1);
        assert_eq!(duration_us(Duration::from_secs(u64::MAX)), u64::MAX);
    }

    fn headers(token: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
        );
        headers
    }

    #[tokio::test]
    async fn absent_or_wrong_credentials_fail_closed() {
        let metrics = HttpMetrics::default();
        let secret = "a".repeat(48);
        for (auth, expected) in [
            (HeaderMap::new(), Some(secret.as_str())),
            (headers(&"b".repeat(48)), Some(secret.as_str())),
            (headers(&secret), None),
            (headers("short"), Some("short")),
        ] {
            let response = endpoint(auth, expected, &metrics);
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        }
    }

    #[tokio::test]
    async fn login_outcome_series_are_also_protected_and_never_contain_identity() {
        let secret = "o".repeat(48);
        let metrics = HttpMetrics::default();
        let denied = endpoint(HeaderMap::new(), Some(&secret), &metrics);
        assert_eq!(denied.status(), StatusCode::NOT_FOUND);
        let response = endpoint(headers(&secret), Some(&secret), &metrics);
        let body = to_bytes(response.into_body(), 100_000).await.unwrap();
        let text = String::from_utf8(body.to_vec()).unwrap();
        assert!(text.contains("tor_admission_observe "));
        assert_eq!(text.matches("tor_admission_total{").count(), 20);
        assert!(!text.contains(&secret));
        assert!(text.contains("tor_auth_login_outcomes_total{outcome=\"lookup_unavailable\"}"));
        assert!(text.contains("tor_auth_login_outcomes_total{outcome=\"rate_limited\"}"));
        for forbidden in ["email=", "user_id", "cookie=", "request_id", "sql_text"] {
            assert!(!text.contains(forbidden), "{forbidden}");
        }
    }

    #[tokio::test]
    async fn secret_does_not_appear_in_metrics_or_response_headers() {
        let secret = "a".repeat(48);
        let metrics = HttpMetrics::default();
        metrics.observe(
            RouteGroup::Catalog,
            StatusGroup::Success,
            Duration::from_millis(40),
        );
        let response = endpoint(headers(&secret), Some(&secret), &metrics);
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let text = String::from_utf8(
            to_bytes(response.into_body(), 100_000)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(text.contains("tor_http_request_duration_seconds_count"));
        assert!(text.contains("tor_flow_observer_active "));
        assert_eq!(
            text.matches("tor_chapter_delivery_responses_total{")
                .count(),
            5
        );
        #[cfg(any(feature = "s3-free", feature = "s3-paid"))]
        {
            assert_eq!(text.matches("tor_chapter_s3_sdk_calls_total{").count(), 24);
            assert_eq!(text.matches("tor_direct_presign_cache_total{").count(), 10);
        }
        assert!(!text.contains("tor_flow_html_candidates_total{"));
        assert!(!text.contains("tor_flow_html_enqueue_dropped_total{"));
        assert!(!text.contains(&secret));
        assert!(!text.contains("authorization"));
    }
}
