//! Administrator-only compact account-visit report; never exposes identities.
use super::{administrator, overview_stage, secure, AudienceQuery, AudienceState};
use axum::{
    extract::{rejection::QueryRejection, Query, State},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use std::time::Duration;
use tokio::time::{timeout_at, Instant};
use tor_recommendations::services::visits::FlowVisitError;

pub(super) async fn page(
    State(state): State<AudienceState>,
    headers: HeaderMap,
    query: Result<Query<AudienceQuery>, QueryRejection>,
) -> Response {
    let started = Instant::now();
    let deadline = started + Duration::from_millis(950);
    match timeout_at(deadline, administrator(&state, &headers)).await {
        Ok(Ok(())) => {}
        Ok(Err(status)) => {
            if cfg!(debug_assertions) && status == StatusCode::SERVICE_UNAVAILABLE {
                eprintln!("TOR_AUDIENCE_VISITS_UNAVAILABLE stage=authorization outcome=unavailable");
            }
            return secure(status);
        }
        Err(_) => {
            if cfg!(debug_assertions) {
                eprintln!("TOR_AUDIENCE_VISITS_UNAVAILABLE stage=authorization outcome=deadline");
            }
            return secure(StatusCode::SERVICE_UNAVAILABLE);
        }
    }
    let auth_ms = started.elapsed().as_millis();
    let Some(_report) = crate::flow_navigation::admit() else {
        if cfg!(debug_assertions) {
            eprintln!("TOR_AUDIENCE_VISITS_UNAVAILABLE stage=admission outcome=busy");
        }
        return secure(StatusCode::SERVICE_UNAVAILABLE);
    };
    let days = match query
        .map_err(|_| StatusCode::BAD_REQUEST)
        .and_then(|Query(query)| query.days())
    {
        Ok(days) => days,
        Err(status) => return secure(status),
    };
    let phase_started = Instant::now();
    let result = timeout_at(deadline, state.visits.report(days)).await;
    let trace = overview_stage(phase_started, &result);
    let report = match result {
        Ok(Ok(report)) => Some(report),
        Ok(Err(FlowVisitError::Invalid)) => return secure(StatusCode::BAD_REQUEST),
        _ => None,
    };
    if cfg!(debug_assertions) && report.is_none() {
        eprintln!(
            "TOR_AUDIENCE_VISITS_UNAVAILABLE stage=report days={days} auth_ms={auth_ms} report={trace:?}"
        );
    }
    secure((
        if report.is_some() {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        },
        super::render::visits::page(days, report.as_ref()),
    ))
}
