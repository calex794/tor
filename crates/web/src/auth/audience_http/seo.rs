//! FLOW-07: read-only provider evidence and a coalesced refresh request, admin only.
use super::{administrator, secure, AudienceState};
use crate::auth_cookies::private_response;
use axum::{
    extract::{
        rejection::{FormRejection, QueryRejection},
        Form, Query, State,
    },
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
};
use serde::Deserialize;
use std::time::Duration;
use tokio::time::{timeout_at, Instant};
use tor_search::{
    domain::seo_analytics::{Provider, SeoAnalyticsError},
    repositories::seo_analytics::PgSeoAnalytics,
};
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Selection {
    days: Option<i32>,
    provider: Option<String>,
    after: Option<String>,
    tab: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Refresh {
    provider: Option<String>,
    action: Option<String>,
    csrf_token: String,
}
pub(super) async fn page(
    State(state): State<AudienceState>,
    headers: HeaderMap,
    query: Result<Query<Selection>, QueryRejection>,
) -> Response {
    let deadline = Instant::now() + Duration::from_millis(950);
    match timeout_at(deadline, administrator(&state, &headers)).await {
        Ok(Ok(())) => (),
        Ok(Err(status)) => return secure(status),
        Err(_) => return secure(StatusCode::SERVICE_UNAVAILABLE),
    }
    let Some(_report) = crate::flow_navigation::admit() else {
        return secure(StatusCode::SERVICE_UNAVAILABLE);
    };
    let Ok(Query(q)) = query else {
        return secure(StatusCode::BAD_REQUEST);
    };
    let days = q.days.unwrap_or(7);
    let Some(provider) = Provider::parse(q.provider.as_deref().unwrap_or("google")) else {
        return secure(StatusCode::BAD_REQUEST);
    };
    let tab = q.tab.as_deref().unwrap_or("traffic");
    if !super::seo_panel::valid(tab) || !matches!(days, 1 | 7 | 30 | 90) {
        return secure(StatusCode::BAD_REQUEST);
    }
    if !matches!(tab, "traffic" | "topics") {
        if q.after.is_some() {
            return secure(StatusCode::BAD_REQUEST);
        }
        let search = tor_search::PgSearch::new(state.accounts.pool().clone());
        let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
        let panel = super::seo_panel::page(tab, &search, provider, &csrf);
        return match timeout_at(deadline, panel).await {
            Ok(html) => secure(private_response(html, &cookies)),
            Err(_) => secure(StatusCode::SERVICE_UNAVAILABLE),
        };
    }
    let store = PgSeoAnalytics::new(state.accounts.pool().clone());
    let topics = tab == "topics";
    let query = if topics {
        let pages = store.page_report(days, provider, q.after.as_deref(), true);
        timeout_at(deadline, pages).await
    } else {
        timeout_at(deadline, store.report(days, provider, q.after.as_deref())).await
    };
    let report = match query {
        Ok(Ok(r)) => Some(r),
        Ok(Err(SeoAnalyticsError::Invalid)) => return secure(StatusCode::BAD_REQUEST),
        _ => None,
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    let status = if report.is_some() {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    secure(private_response(
        (
            status,
            super::render::seo::page(days, provider, report.as_ref(), &csrf, topics),
        ),
        &cookies,
    ))
}
pub(super) async fn refresh(
    State(state): State<AudienceState>,
    headers: HeaderMap,
    form: Result<Form<Refresh>, FormRejection>,
) -> Response {
    let deadline = Instant::now() + Duration::from_millis(950);
    match timeout_at(deadline, administrator(&state, &headers)).await {
        Ok(Ok(())) => (),
        Ok(Err(status)) => return secure(status),
        Err(_) => return secure(StatusCode::SERVICE_UNAVAILABLE),
    }
    let Ok(Form(body)) = form else {
        return secure(StatusCode::BAD_REQUEST);
    };
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &body.csrf_token)
    {
        return secure(StatusCode::FORBIDDEN);
    }
    if let Some(action) = body.action {
        if action != "pause_indexnow" || body.provider.is_some() {
            return secure(StatusCode::BAD_REQUEST);
        }
        let search = tor_search::PgSearch::new(state.accounts.pool().clone());
        return match timeout_at(deadline, search.indexnow_pause_hour()).await {
            Ok(Ok(true)) => secure(Redirect::to("/odmen/audience/seo?tab=indexnow")),
            Ok(Ok(false)) => secure(StatusCode::CONFLICT),
            _ => secure(StatusCode::SERVICE_UNAVAILABLE),
        };
    }
    let Some(provider) = body.provider.as_deref().and_then(Provider::parse) else {
        return secure(StatusCode::BAD_REQUEST);
    };
    let store = PgSeoAnalytics::new(state.accounts.pool().clone());
    let refreshed = timeout_at(deadline, store.request_refresh(provider)).await;
    match refreshed {
        Ok(Ok(_)) => secure(Redirect::to(&format!(
            "/odmen/audience/seo?provider={}",
            provider.key()
        ))),
        _ => secure(StatusCode::SERVICE_UNAVAILABLE),
    }
}
