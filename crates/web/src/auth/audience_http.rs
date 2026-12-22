//! FLOW: site-administrator access to reading, discovery and saved page views.
//! No tracking identifier, collection switch, SQL or operator-password fallback.
mod books;
mod canonical;
mod commerce;
mod duration;
mod funnel;
mod groups;
mod public_pages;
mod publications;
mod quality;
mod reading_episodes;
mod reading_hours;
mod render;
mod returns;
mod seo;
mod signals;
mod visits;

use crate::auth_cookies::{private_response, CookiePolicy};
use axum::{
    extract::{rejection::QueryRejection, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use serde::Deserialize;
use std::time::Duration;
use tokio::time::{timeout_at, Instant};
use tor_accounts::{repositories::PgAccounts, services::security::session_token_digest};
use tor_reading::{
    repositories::{audience::PgAudience, returns::PgReadingReturns},
    services::audience::AudienceError,
};
use tor_recommendations::{
    repositories::audience::PgDiscoveryAudience, services::audience::DiscoveryError,
};
use tor_traffic_behavior::{repositories::PgFlowAudience, services::audience::FlowHourlyError};

#[derive(Clone)]
struct AudienceState {
    quality: quality::Cache,
    duration: duration::Cache,
    accounts: PgAccounts,
    cookies: CookiePolicy,
    store: PgAudience,
    discovery: PgDiscoveryAudience,
    traffic: PgFlowAudience,
    returns: PgReadingReturns,
    visits: tor_recommendations::repositories::visits::PgFlowVisits,
    funnel: tor_recommendations::repositories::flow_funnel::PgFlowFunnel,
    capture: tor_reading::repositories::flow_capture::PgFlowCapture,
    public_pages: tor_search::repositories::public_pages::PgPublicPages,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
enum AudienceView {
    #[default]
    Overview,
    ReadingHours,
    ReadingEpisodes,
    PublicationTrends,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct AudienceQuery {
    days: Option<i32>,
    time_zone: Option<String>,
    #[serde(default)]
    view: AudienceView,
}

impl AudienceQuery {
    fn days(&self) -> Result<i32, StatusCode> {
        match self.days.unwrap_or(7) {
            days @ (1 | 7 | 30 | 90) => Ok(days),
            _ => Err(StatusCode::BAD_REQUEST),
        }
    }
}

pub(crate) fn routes(accounts: PgAccounts, cookies: CookiePolicy) -> Router {
    let store = PgAudience::new(accounts.pool().clone());
    let discovery = PgDiscoveryAudience::new(accounts.pool().clone());
    let traffic = PgFlowAudience::new(accounts.pool().clone());
    let returns = PgReadingReturns::new(accounts.pool().clone());
    let visits =
        tor_recommendations::repositories::visits::PgFlowVisits::new(accounts.pool().clone());
    let funnel =
        tor_recommendations::repositories::flow_funnel::PgFlowFunnel::new(accounts.pool().clone());
    let capture =
        tor_reading::repositories::flow_capture::PgFlowCapture::new(accounts.pool().clone());
    let public_pages =
        tor_search::repositories::public_pages::PgPublicPages::new(accounts.pool().clone());
    Router::new()
        .route("/odmen/audience", get(page))
        .route("/odmen/audience/signals", get(signals::page))
        .route("/odmen/audience/pages", get(public_pages::page))
        .route("/odmen/audience/seo", get(seo::page))
        .route(
            "/odmen/audience/seo/refresh",
            axum::routing::post(seo::refresh).layer(axum::extract::DefaultBodyLimit::max(4096)),
        )
        .route("/odmen/audience/books", get(books::page))
        .route("/odmen/audience/commerce", get(commerce::page))
        .route("/odmen/audience/reading", get(canonical::page))
        .route("/odmen/audience/groups", get(groups::page))
        .route("/odmen/audience/returns", get(returns::page))
        .route("/odmen/audience/visits", get(visits::page))
        .route("/odmen/audience/funnel", get(funnel::page))
        .with_state(AudienceState {
            quality: quality::Cache::default(),
            duration: duration::Cache::default(),
            accounts,
            cookies,
            store,
            discovery,
            traffic,
            returns,
            visits,
            funnel,
            capture,
            public_pages,
        })
}

fn secure(body: impl IntoResponse) -> Response {
    let mut response = private_response(body, &[]);
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
}

async fn administrator(state: &AudienceState, headers: &HeaderMap) -> Result<(), StatusCode> {
    let token = state
        .cookies
        .session_token(headers)
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let _auth = crate::flow_navigation::admit_auth()
        .await
        .ok_or_else(|| {
            if cfg!(debug_assertions) {
                eprintln!("TOR_AUDIENCE_AUTH_UNAVAILABLE stage=admission outcome=busy");
            }
            StatusCode::SERVICE_UNAVAILABLE
        })?;
    let digest = session_token_digest(&token);
    let actor = state
        .accounts
        .session_actor(&digest)
        .await
        .map_err(|_| {
            if cfg!(debug_assertions) {
                eprintln!("TOR_AUDIENCE_AUTH_UNAVAILABLE stage=session outcome=repository_error");
            }
            StatusCode::SERVICE_UNAVAILABLE
        })?
        .ok_or(StatusCode::UNAUTHORIZED)?;
    if !actor.administrator {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(())
}

// Debug-build diagnostics contain only fixed phase names, outcomes and elapsed
// times. Never emit account identity, report contents, SQL or a database URL.
fn overview_stage<T, E>(
    started: Instant,
    result: &Result<Result<T, E>, tokio::time::error::Elapsed>,
) -> (&'static str, u128) {
    let outcome = match result {
        Ok(Ok(_)) => "ok",
        Ok(Err(_)) => "repository_error",
        Err(_) => "deadline",
    };
    (outcome, started.elapsed().as_millis())
}

async fn page(
    State(state): State<AudienceState>,
    headers: HeaderMap,
    query: Result<Query<AudienceQuery>, QueryRejection>,
) -> Response {
    // One deadline covers fresh authorization and all independent aggregate reads.
    let started = Instant::now();
    let deadline = started + Duration::from_millis(950);
    match timeout_at(deadline, administrator(&state, &headers)).await {
        Ok(Ok(())) => {}
        Ok(Err(status)) => {
            if cfg!(debug_assertions) && status == StatusCode::SERVICE_UNAVAILABLE {
                eprintln!(
                    "TOR_AUDIENCE_OVERVIEW_UNAVAILABLE stage=authorization outcome=unavailable"
                );
            }
            return secure(status);
        }
        Err(_) => {
            if cfg!(debug_assertions) {
                eprintln!("TOR_AUDIENCE_OVERVIEW_UNAVAILABLE stage=authorization outcome=deadline");
            }
            return secure(StatusCode::SERVICE_UNAVAILABLE);
        }
    }
    let auth_ms = started.elapsed().as_millis();
    let Some(_report) = crate::flow_navigation::admit() else {
        if cfg!(debug_assertions) {
            eprintln!("TOR_AUDIENCE_OVERVIEW_UNAVAILABLE stage=admission outcome=busy");
        }
        return secure(StatusCode::SERVICE_UNAVAILABLE);
    };
    // Carry extractor errors through authorization, and secure error responses too.
    let (days, zone, view) =
        match query
            .map_err(|_| StatusCode::BAD_REQUEST)
            .and_then(|Query(query)| {
                let zone = tor_traffic_behavior::services::observed_audience::validate_zone(
                    query.time_zone.as_deref().unwrap_or("UTC"),
                )
                .map_err(|_| StatusCode::BAD_REQUEST)?;
                Ok((query.days()?, zone, query.view))
            }) {
            Ok(selection) => selection,
            Err(status) => return secure(status),
        };
    if view == AudienceView::PublicationTrends {
        if zone != "UTC" {
            return secure(StatusCode::BAD_REQUEST);
        }
        return publications::page(&state, &headers, days, deadline).await;
    }
    if view == AudienceView::ReadingEpisodes {
        if zone != "UTC" {
            return secure(StatusCode::BAD_REQUEST);
        }
        return reading_episodes::page(&state, days, deadline).await;
    }
    if view == AudienceView::ReadingHours {
        return reading_hours::page(&state, days, zone, deadline).await;
    }
    let hours_supported = matches!(days, 1 | 7);
    // Each adapter owns its SQL transaction. Do not fan one request
    // out to five simultaneous connections in the shared application pool.
    let phase_started = Instant::now();
    let reading = timeout_at(deadline, state.store.report(days)).await;
    let reading_trace = overview_stage(phase_started, &reading);
    let phase_started = Instant::now();
    let intents = timeout_at(deadline, state.store.intent_report(days)).await;
    let intents_trace = overview_stage(phase_started, &intents);
    let phase_started = Instant::now();
    let sources = timeout_at(deadline, state.discovery.report(days)).await;
    let sources_trace = overview_stage(phase_started, &sources);
    let phase_started = Instant::now();
    let observed = timeout_at(deadline, state.traffic.observed_health_report(days, zone)).await;
    let observed_trace = overview_stage(phase_started, &observed);
    let (hours, hours_trace) = if hours_supported {
        let phase_started = Instant::now();
        let result = timeout_at(deadline, state.traffic.report(days)).await;
        let trace = overview_stage(phase_started, &result);
        (result.ok(), trace)
    } else {
        (None, ("not_required", 0))
    };
    if matches!(reading, Ok(Err(AudienceError::Invalid)))
        || matches!(intents, Ok(Err(AudienceError::Invalid)))
        || matches!(sources, Ok(Err(DiscoveryError::Invalid)))
        || matches!(hours, Some(Err(FlowHourlyError::Invalid)))
    {
        return secure(StatusCode::BAD_REQUEST);
    }
    let reading = reading.ok().and_then(Result::ok);
    let intents = intents.ok().and_then(Result::ok);
    let sources = sources.ok().and_then(Result::ok);
    let hours = hours.and_then(Result::ok);
    let observed = observed.ok().and_then(Result::ok);
    // Optional fixed-row snapshot. Never let the new overview initiate
    // aggregation, or change the availability of the existing reports.
    let catalogue = if Instant::now() < deadline {
        let store = tor_recommendations::repositories::exposure::PgFlowEngine::new(
            state.accounts.pool().clone(),
        );
        timeout_at(
            deadline.min(Instant::now() + Duration::from_millis(100)),
            store.reading_catalog_snapshot(days),
        )
        .await
        .ok()
        .and_then(Result::ok)
        .flatten()
    } else {
        None
    };
    let status = if reading.is_some()
        && intents.is_some()
        && sources.is_some()
        && observed.is_some()
        && (!hours_supported || hours.is_some())
    {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    if cfg!(debug_assertions) && status == StatusCode::SERVICE_UNAVAILABLE {
        eprintln!(
            "TOR_AUDIENCE_OVERVIEW_UNAVAILABLE days={days} elapsed_ms={} auth_ms={auth_ms} reading={reading_trace:?} intents={intents_trace:?} sources={sources_trace:?} observed={observed_trace:?} hours={hours_trace:?}",
            started.elapsed().as_millis()
        );
    }
    secure((
        status,
        render::page(
            days,
            (reading.as_ref(), intents.as_ref(), catalogue.as_ref()),
            sources.as_ref(),
            hours.as_ref(),
            crate::ril::flow_capture_counters(),
            crate::ril::pump_health_snapshot(),
            (
                zone,
                observed.as_ref().map(|value| &value.0),
                observed.as_ref().and_then(|value| value.1.as_ref()),
            ),
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{header, Uri};

    #[tokio::test]
    async fn overview_diagnostic_classifies_without_exposing_errors() {
        let started = Instant::now();
        let ok: Result<Result<(), ()>, tokio::time::error::Elapsed> = Ok(Ok(()));
        let error: Result<Result<(), ()>, tokio::time::error::Elapsed> = Ok(Err(()));
        assert_eq!(overview_stage(started, &ok).0, "ok");
        assert_eq!(overview_stage(started, &error).0, "repository_error");
        let expired = timeout_at(Instant::now(), std::future::pending::<Result<(), ()>>()).await;
        assert_eq!(overview_stage(started, &expired).0, "deadline");
    }

    #[test]
    fn only_bounded_periods_are_accepted() {
        assert_eq!(AudienceQuery::default().days(), Ok(7));
        for days in [1, 7, 30, 90] {
            let uri: Uri = format!("/odmen/audience?days={days}").parse().unwrap();
            let query = Query::<AudienceQuery>::try_from_uri(&uri).unwrap();
            assert_eq!(query.days(), Ok(days));
        }
        for raw in [
            "days=0",
            "days=-1",
            "days=8",
            "days=91",
            "days=abc",
            "days=7&days=1",
            "reader=8",
        ] {
            let uri: Uri = format!("/odmen/audience?{raw}").parse().unwrap();
            let result = Query::<AudienceQuery>::try_from_uri(&uri)
                .map_err(|_| StatusCode::BAD_REQUEST)
                .and_then(|Query(query)| query.days());
            assert_eq!(result, Err(StatusCode::BAD_REQUEST), "{raw}");
        }
    }

    #[test]
    fn time_view_is_explicit_and_unknown_values_are_rejected() {
        assert_eq!(AudienceQuery::default().view, AudienceView::Overview);
        for (value, expected) in [
            ("overview", AudienceView::Overview),
            ("reading_hours", AudienceView::ReadingHours),
            ("reading_episodes", AudienceView::ReadingEpisodes),
            ("publication_trends", AudienceView::PublicationTrends),
        ] {
            let uri: Uri = format!("/odmen/audience?view={value}").parse().unwrap();
            let query = Query::<AudienceQuery>::try_from_uri(&uri).unwrap();
            assert_eq!(query.view, expected);
        }
        for value in ["", "reading", "HTML", "reading_hours&view=overview"] {
            let uri: Uri = format!("/odmen/audience?view={value}").parse().unwrap();
            assert!(Query::<AudienceQuery>::try_from_uri(&uri).is_err());
        }
    }

    #[test]
    fn success_and_errors_are_private_and_not_indexable() {
        for status in [
            StatusCode::OK,
            StatusCode::BAD_REQUEST,
            StatusCode::UNAUTHORIZED,
            StatusCode::FORBIDDEN,
            StatusCode::SERVICE_UNAVAILABLE,
        ] {
            let response = secure(status);
            assert_eq!(response.status(), status);
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            assert_eq!(response.headers()["x-robots-tag"], "noindex, nofollow");
            assert!(response.headers()["content-security-policy"]
                .to_str()
                .unwrap()
                .contains("script-src 'none'"));
        }
    }
}
