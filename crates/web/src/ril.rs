//! Passive, one-pass Axum adapter for the independent RIL classifier.
//! No authorization, anti-bot policy, database writes or unbounded metrics here.
use axum::{
    body::Body,
    extract::{MatchedPath, State},
    http::{header::HeaderName, HeaderValue, Method, Request, StatusCode},
    middleware::{self, Next},
    response::Response,
    Router,
};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    OnceLock,
};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tor_observability::services::trace::{SqlEvidence, SqlSpan};
use tor_route_intelligence::{classify, RouteObservation};
use tor_traffic_behavior::SqlCostEvent;

pub(crate) mod flow;
pub(crate) mod home_perf;
mod sqlx_observer;
use tor_traffic_behavior::{
    repositories::PgRilRollups,
    services::{PgPumpMonitor, PgPumpSnapshot, PgRollupPump},
    BehaviorEvent, LatencyGroup, RouteCode, StatusGroup, TrafficRecorder,
};

/// Install the numerical-only SQLx subscriber during startup (before any DB work).
pub(crate) fn activate_sqlx_observation() -> bool {
    sqlx_observer::install_for_process()
}

// One bounded worker per process, shared across all router variants and clones.
// No pseudo-user is derived from an unverified cookie, IP, or query string.
static TRAFFIC: OnceLock<TrafficRecorder> = OnceLock::new();
static RIL_PUMP_MONITOR: OnceLock<PgPumpMonitor> = OnceLock::new();
// PERF-02g: no user-derived or request-derived identifiers are stored.
static CI_POOL_TIMING_ON: OnceLock<bool> = OnceLock::new();
static CI_POOL_SAMPLE_COUNTER: AtomicU64 = AtomicU64::new(0);
static CI_HOME_SAMPLE_COUNTER: AtomicU64 = AtomicU64::new(0);
static UNKNOWN_MATCHED: AtomicU64 = AtomicU64::new(0);
static UNKNOWN_UNMATCHED: AtomicU64 = AtomicU64::new(0);

/// Process-local heartbeat. None means no PostgreSQL pump was started here.
pub(crate) fn pump_health_snapshot() -> Option<PgPumpSnapshot> {
    RIL_PUMP_MONITOR.get().map(PgPumpMonitor::snapshot)
}

/// Operator-only, lock-free aggregate loss counters. Does not inspect user paths.
pub(crate) fn dropped_telemetry_counters() -> Option<(u64, u64)> {
    TRAFFIC
        .get()
        .map(|recorder| (recorder.dropped_events(), recorder.dropped_path_events()))
}

/// Process-local FLOW queue coverage only, without identity or path labels.
/// An uninitialized recorder means unavailable, not zero visitors.
pub(crate) fn flow_capture_counters() -> Option<(u64, u64)> {
    TRAFFIC.get().map(TrafficRecorder::flow_coverage_counts)
}

/// Actual classifier misses, not the legacy 15-group Unknown bucket.
pub(crate) fn unclassified_counts() -> Option<(u64, u64)> {
    TRAFFIC.get().map(|_| {
        (
            UNKNOWN_MATCHED.load(Ordering::Relaxed),
            UNKNOWN_UNMATCHED.load(Ordering::Relaxed),
        )
    })
}

pub(crate) fn path_report_for_diagnostics() -> Option<tor_traffic_behavior::PathReport> {
    TRAFFIC.get()?.path_report_for_diagnostics()
}

pub(crate) fn start_pg_background(repo: PgRilRollups) {
    pg_pump(repo).spawn_background();
}

pub(crate) fn pg_pump(repo: PgRilRollups) -> PgRollupPump {
    let recorder = TRAFFIC
        .get_or_init(|| TrafficRecorder::start(10_000, 1_024))
        .clone();
    // The monitor is installed before the first 10-second cycle; a stopped
    // or hung task eventually becomes stale even if no jobs were queued.
    let monitor = RIL_PUMP_MONITOR.get_or_init(PgPumpMonitor::default).clone();
    PgRollupPump::with_monitor(repo, recorder, monitor)
}

pub(crate) fn instrument(router: Router) -> Router {
    let recorder = TRAFFIC
        .get_or_init(|| TrafficRecorder::start(10_000, 1_024))
        .clone();
    instrument_with_recorder(router, recorder)
}

/// Instrument an additional router before it is merged into an already
/// instrumented application. It shares the same process recorder but does not
/// install a second fallback route.
pub(crate) fn instrument_additional(router: Router) -> Router {
    let recorder = TRAFFIC
        .get_or_init(|| TrafficRecorder::start(10_000, 1_024))
        .clone();
    router
        .layer(middleware::from_fn(crate::http_error_pages::render_errors))
        .layer(middleware::from_fn_with_state(recorder, observe))
}

fn instrument_with_recorder(router: Router, recorder: TrafficRecorder) -> Router {
    // A known route returning 404 remains known; an unregistered URL is unknown.
    // Return the same 404 as Axum's default without echoing the URL.
    router
        .fallback(|| async { StatusCode::NOT_FOUND })
        .layer(middleware::from_fn(crate::http_error_pages::render_errors))
        .layer(middleware::from_fn_with_state(recorder, observe))
}

// Exact registered Axum path, never a raw client URL or coarse RIL route family.
fn is_measured_book_get(template: Option<&str>, method: &Method) -> bool {
    template == Some("/books/{id}") && method == Method::GET
}

fn is_measured_home_get(template: Option<&str>, method: &Method) -> bool {
    template == Some("/") && method == Method::GET
}

// A periodic 1-in-16 counter aliases with two equal-rate k6 scenarios.
// SplitMix64 scrambles sequential completion numbers without any identity,
// clock, random input, allocation, hashing of URLs or session data.
fn sample_perf02_book_get(sequence: u64) -> bool {
    let mut x = sequence.wrapping_add(0x9E3779B97F4A7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D049BB133111EB);
    (x ^ (x >> 31)) & 15 == 0
}

async fn observe(
    State(recorder): State<TrafficRecorder>,
    mut request: Request<Body>,
    next: Next,
) -> Response {
    // MatchedPath comes from Axum's route registry, NOT URI.path(), query or headers.
    let template = request
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str);
    let passport = classify(template, request.method().as_str());
    if !passport.route_known {
        let counter = if template.is_some() {
            &UNKNOWN_MATCHED
        } else {
            &UNKNOWN_UNMATCHED
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }
    // MatchedPath is a registered template, never a client-provided URL.
    let measured_book_get = is_measured_book_get(template, request.method());
    let measured_home_get = is_measured_home_get(template, request.method());
    let flow_request = flow::FlowRequest::new(template, request.method(), request.headers());
    request.extensions_mut().insert(passport);
    let trace_id = crate::observability::new_trace_id();
    request.extensions_mut().insert(trace_id);
    let started = Instant::now();
    // CI-only ~1-in-16 samples of exact registered GET routes.
    // Checkout includes liveness/connection setup, not just queue wait.
    let sample_enabled = *CI_POOL_TIMING_ON.get_or_init(|| {
        std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
            && std::env::var("TOR_CI_PERF02_POOL_TIMING").as_deref() == Ok("1")
    });
    let sample_home = sample_enabled
        && measured_home_get
        && sample_perf02_book_get(CI_HOME_SAMPLE_COUNTER.fetch_add(1, Ordering::Relaxed));
    let ((mut response, sql_measurement), home_phases) = home_perf::observe(
        sqlx_observer::observe(next.run(request), started),
        sample_home,
    )
    .await;
    let elapsed = started.elapsed();
    let status = response.status().as_u16();
    if let Some(report) = home_phases {
        let epoch_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        home_perf::emit(
            report,
            epoch_ms,
            status,
            elapsed.as_micros(),
            sql_measurement.as_ref(),
        );
    }
    if sample_enabled
        && measured_book_get
        && sample_perf02_book_get(CI_POOL_SAMPLE_COUNTER.fetch_add(1, Ordering::Relaxed))
        && let Some(measured) = sql_measurement.as_ref()
    {
        let epoch_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        eprintln!(
            concat!(
                "TOR_PERF02_POOL_SAMPLE epoch_ms={} status={} http_us={} ",
                "queries={} acquires={} acquire_total_us={} acquire_max_us={}"
            ),
            epoch_ms,
            status,
            elapsed.as_micros(),
            measured.queries,
            measured.pool_acquires,
            measured.pool_acquire_elapsed_us,
            measured.pool_acquire_max_us
        );
    }
    let observation = RouteObservation::new(passport, status, elapsed);
    crate::observability::record_http(passport.route_family, status, elapsed);
    // Sample only after the complete request, never independently per SQLx event.
    let sqlx = sql_measurement.as_ref().map(|measurement| SqlEvidence {
        observed_queries: measurement.queries,
        observed_elapsed_us: measurement.elapsed_us,
        spans: measurement.samples[..usize::from(measurement.captured)]
            .iter()
            .map(|sample| SqlSpan {
                completed_at_us: sample.completed_at_us,
                elapsed_us: sample.elapsed_us,
            })
            .collect(),
        uncaptured_spans: measurement.uncaptured,
    });
    let correlated_job = response
        .extensions()
        .get::<crate::observability::CorrelatedJobEnqueued>()
        .is_some();
    let trace = crate::observability::finish_trace(
        trace_id,
        passport.route_family,
        status,
        elapsed,
        sqlx,
        correlated_job,
    );
    response.headers_mut().insert(
        HeaderName::from_static("x-request-id"),
        HeaderValue::from_str(&format!("{:032x}", trace_id.0)).expect("hexadecimal request ID"),
    );
    response.extensions_mut().insert(trace);
    // Route/provenance and numeric diagnostics remain active. No response
    // marker, session, old HMAC setting or consent row can identify a visitor.
    let subject = None;
    // FLOW receives only a finite HTML category and coarse source hint.
    // Anonymous requests can be counted as pageviews, NOT as unique humans.
    let flow_pageview = flow_request.observed(
        status,
        response.headers(),
        passport.route_known,
        subject.is_some(),
    );
    // SQLx events are counted only within this request task; background tasks
    // remain excluded. Zero is genuine only when the subscriber was installed.
    if let Some(measured) = sql_measurement {
        let _ = recorder.try_record_sql(SqlCostEvent {
            route: RouteCode::from_family(passport.route_family),
            observed_queries: measured.queries,
            sqlx_elapsed_us: measured.elapsed_us,
        });
    }
    // Anonymous counters remain independent from personal behavior paths.
    let _accepted = recorder.try_record_with_flow(
        BehaviorEvent {
            route: RouteCode::from_family(passport.route_family),
            status: StatusGroup::from_status(status),
            latency: LatencyGroup::from_elapsed(elapsed),
            subject,
            at_millis: recorder.uptime_millis(),
        },
        flow_pageview,
    );
    response.extensions_mut().insert(observation);
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::to_bytes,
        extract::Extension,
        http::Method,
        routing::{get, post},
    };
    use tor_route_intelligence::{CostClass, RoutePassport, StatusBucket};
    use tower::ServiceExt;

    async fn family(Extension(passport): Extension<RoutePassport>) -> &'static str {
        passport.route_family
    }

    #[tokio::test]
    async fn real_request_feeds_bounded_behavior_worker() {
        let recorder = TrafficRecorder::start(10, 16);
        let app = instrument_with_recorder(
            Router::new().route("/books/{id}", get(family)),
            recorder.clone(),
        );
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/books/102?password=PRIVATE")
                    .header("cookie", "session=UNVERIFIED-MUST-NOT-BECOME-SUBJECT")
                    .header("x-request-id", "CLIENT-CANNOT-CHOOSE-TRACE")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let request_id = response
            .headers()
            .get("x-request-id")
            .expect("server-generated request ID")
            .to_str()
            .unwrap();
        assert_eq!(request_id.len(), 32);
        assert_ne!(request_id, "CLIENT-CANNOT-CHOOSE-TRACE");
        let trace = response
            .extensions()
            .get::<tor_observability::services::trace::RequestTrace>()
            .expect("correlated internal request trace");
        assert_eq!(format!("{:032x}", trace.trace_id), request_id);
        let view = recorder.snapshot_for_diagnostics().expect("bounded worker");
        assert_eq!(view.total, 1);
        assert_eq!(view.count_route(RouteCode::Books), 1);
        assert_eq!(view.active_subjects, 0);
        assert_eq!(view.dropped_events, 0);
        let paths = recorder
            .path_report_for_diagnostics()
            .expect("offline path report");
        assert_eq!(paths.assessed_events, 0);
        assert_eq!(paths.active_subjects, 0);
    }

    #[tokio::test]
    async fn matched_path_injects_bounded_passport_and_observation() {
        let app = instrument(Router::new().route("/books/{id}", get(family)));
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/books/18446744073709551615?token=SECRET")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let observed = *response
            .extensions()
            .get::<RouteObservation>()
            .expect("observation");
        assert!(observed.passport.route_known);
        assert_eq!(observed.passport.route_family, "/books/");
        assert_eq!(observed.status_bucket, StatusBucket::Success);
        assert!(response.headers().get("x-ril-passport").is_none());
        let text = to_bytes(response.into_body(), 256).await.unwrap();
        assert_eq!(text.as_ref(), b"/books/");
    }

    #[tokio::test]
    async fn additional_router_keeps_ril_observation_when_merged_later() {
        let app = instrument_additional(
            Router::new().route("/me/books/{book_id}/chapters/import-queue", post(family)),
        );
        let response = app
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/me/books/42/chapters/import-queue")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let observed = response
            .extensions()
            .get::<RouteObservation>()
            .expect("additional route must be observed");
        assert!(observed.passport.route_known);
        assert_eq!(observed.passport.route_family, "/me/");
        assert_eq!(observed.passport.cost_class, CostClass::Write);
    }

    #[tokio::test]
    async fn unregistered_route_is_diagnostics_only_and_not_authorized_by_ril() {
        let app = instrument(Router::new().route("/new/{id}", get(family)));
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/new/42?secret=DO-NOT-LOG")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let observed = response
            .extensions()
            .get::<RouteObservation>()
            .expect("observation");
        assert!(!observed.passport.route_known);
        assert_eq!(observed.passport.route_family, "/unknown/");
        assert_eq!(response.status(), StatusCode::OK); // RIL must not become an ACL.
    }

    #[tokio::test]
    async fn method_overrides_are_observable_without_changing_http_methods() {
        let app = instrument(Router::new().route("/login", get(family).post(family)));
        let get_response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/login")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let post_response = app
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/login")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            get_response
                .extensions()
                .get::<RouteObservation>()
                .unwrap()
                .passport
                .cost_class,
            CostClass::CheapRead
        );
        assert_eq!(
            post_response
                .extensions()
                .get::<RouteObservation>()
                .unwrap()
                .passport
                .cost_class,
            CostClass::Write
        );
    }

    #[tokio::test]
    async fn unmatched_path_preserves_404_and_no_raw_url_labels() {
        let app = instrument(Router::new().route("/catalog", get(family)));
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/secret/path/ABC?signature=SECRET")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let obs = response
            .extensions()
            .get::<RouteObservation>()
            .expect("fallback observation");
        assert_eq!(obs.passport.route_family, "/unknown/");
        assert_eq!(obs.status_bucket, StatusBucket::ClientError);
        let debug = format!("{obs:?}");
        assert!(!debug.contains("SECRET"));
        assert!(!debug.contains("ABC"));
    }
    #[test]
    fn perf02g_hash_sampling_covers_both_alternating_load_scenarios() {
        // Alternating guest/reader completions caused every-16th sampling
        // to lock onto just one cohort. Verify both positions are represented.
        let even = (0..3200_u64)
            .filter(|sequence| sequence.is_multiple_of(2) && sample_perf02_book_get(*sequence))
            .count();
        let odd = (0..3200_u64)
            .filter(|sequence| !sequence.is_multiple_of(2) && sample_perf02_book_get(*sequence))
            .count();
        assert!(even > 40 && even < 160, "even cohort: {even}");
        assert!(odd > 40 && odd < 160, "odd cohort: {odd}");
    }

    #[test]
    fn perf02g_measurement_matches_registered_book_get_not_route_family() {
        assert_eq!(classify(Some("/books/{id}"), "GET").route_family, "/books/");
        assert!(is_measured_book_get(Some("/books/{id}"), &Method::GET));
        assert!(!is_measured_book_get(Some("/books/{id}"), &Method::POST));
        assert!(!is_measured_book_get(
            Some("/books/{id}/comments"),
            &Method::GET
        ));
        assert!(!is_measured_book_get(Some("/me/books/{id}"), &Method::GET));
        assert!(!is_measured_book_get(None, &Method::GET));
    }

    #[test]
    fn home_timing_matches_only_registered_root_get() {
        assert!(is_measured_home_get(Some("/"), &Method::GET));
        assert!(!is_measured_home_get(Some("/"), &Method::HEAD));
        assert!(!is_measured_home_get(Some("/"), &Method::POST));
        assert!(!is_measured_home_get(Some("/books/{id}"), &Method::GET));
        assert!(!is_measured_home_get(None, &Method::GET));
        assert!(!is_measured_book_get(Some("/"), &Method::GET));
    }

    #[tokio::test]
    async fn flow_02_real_html_is_recorded_but_api_and_bots_are_not() {
        use axum::response::Html;
        let recorder = TrafficRecorder::start(8, 64);
        let app = instrument_with_recorder(
            Router::new()
                .route("/books/{id}", get(|| async { Html("<p>read</p>") }))
                .route("/api/v1/books", get(|| async { Html("<p>not a page</p>") })),
            recorder.clone(),
        );
        for (url, bot) in [
            ("/books/10?private=DO_NOT_STORE", false),
            ("/api/v1/books", false),
            ("/books/20", true),
        ] {
            let mut builder = Request::builder().uri(url);
            if bot {
                builder = builder.header("user-agent", "Googlebot/2.1");
            }
            let response = app
                .clone()
                .oneshot(builder.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
        }
        let delta = recorder.drain_for_persistence().unwrap();
        assert_eq!(delta.route_rows().iter().map(|r| r.count).sum::<i64>(), 3);
        assert_eq!(delta.flow_rows().len(), 1);
        let row = delta.flow_rows()[0];
        assert_eq!(row.surface, 2);
        assert_eq!(row.html_requests, 1);
        assert_eq!(row.opted_in_html_requests, 0);
        assert_eq!(row.observed_opted_in_visit_starts, 0);
    }
}
