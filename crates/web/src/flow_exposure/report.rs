use super::Runtime;
use crate::auth_cookies::private_response;
use axum::{
    extract::{rejection::QueryRejection, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use std::time::Duration;
use tokio::time::{timeout_at, Instant};
use tor_accounts::services::security::session_token_digest;
use tor_reading::repositories::audience::PgAudience;
use tor_recommendations::domain::exposure::{ExposureError, ExposureFilter, ObservationClass};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReportWindow {
    Calendar,
    Closed,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Selection {
    days: Option<i32>,
    surface: Option<String>,
    source: Option<String>,
    campaign: Option<String>,
    after: Option<i64>,
    class: Option<String>,
    group: Option<String>,
    label: Option<String>,
    window: Option<String>,
    dataset: Option<String>,
    view: Option<String>,
    book: Option<i64>,
}
impl Selection {
    fn dataset(&self, compact_default: bool) -> Result<Option<&'static str>, ExposureError> {
        match self.dataset.as_deref() {
            None if compact_default => Ok(Some("compact")),
            None => Ok(None),
            Some("compact") => Ok(Some("compact")),
            Some("legacy") => Ok(Some("legacy")),
            _ => Err(ExposureError::Invalid),
        }
    }

    fn detail_days(&self) -> Result<Option<i32>, ExposureError> {
        if self
            .book
            .is_some_and(|id| id <= 0 || self.view.as_deref() != Some("account-reach"))
        {
            return Err(ExposureError::Invalid);
        }
        match self.view.as_deref() {
            None => Ok(None),
            Some("reading-sessions" | "account-reach") => {
                let days = self.days.unwrap_or(7);
                if !matches!(days, 1 | 7 | 30 | 90)
                    || self.surface.is_some()
                    || self.source.is_some()
                    || self.campaign.is_some()
                    || self.after.is_some()
                    || self.class.is_some()
                    || self.group.is_some()
                    || self.label.is_some()
                    || self.window.is_some()
                    || self.dataset.is_some()
                {
                    return Err(ExposureError::Invalid);
                }
                Ok(Some(days))
            }
            _ => Err(ExposureError::Invalid),
        }
    }

    fn filter(self) -> Result<(ExposureFilter, ReportWindow), ExposureError> {
        let _ = self.dataset(false)?;
        let window = match self.window.as_deref().unwrap_or("") {
            "" | "calendar" => ReportWindow::Calendar,
            "closed" => ReportWindow::Closed,
            _ => return Err(ExposureError::Invalid),
        };
        let surface = self
            .surface
            .filter(|s| !s.is_empty())
            .map(|s| s.parse().map_err(|_| ExposureError::Invalid))
            .transpose()?;
        let editorial = match self.source.as_deref().unwrap_or("") {
            "" => None,
            "editorial" => Some(true),
            "organic" => Some(false),
            _ => return Err(ExposureError::Invalid),
        };
        let class = match self.class.as_deref().unwrap_or("") {
            "" => None,
            "unknown" => Some(ObservationClass::Unknown),
            "low" => Some(ObservationClass::LowObserved),
            "observed" => Some(ObservationClass::Observed),
            _ => return Err(ExposureError::Invalid),
        };
        let group = match self.group.as_deref().unwrap_or("") {
            "" => {
                if self.label.as_ref().is_some_and(|l| !l.is_empty()) {
                    return Err(ExposureError::Invalid);
                }
                None
            }
            "genre" | "tag" => Some((self.group.unwrap(), self.label.unwrap_or_default())),
            _ => return Err(ExposureError::Invalid),
        };
        let campaign = self
            .campaign
            .filter(|s| !s.is_empty())
            .map(|s| s.parse().map_err(|_| ExposureError::Invalid))
            .transpose()?;
        if campaign.is_some() && editorial == Some(false) {
            return Err(ExposureError::Invalid);
        }
        let filter = ExposureFilter {
            days: self.days.unwrap_or(7),
            surface,
            after: self.after.unwrap_or(0),
            class,
            group,
            campaign,
            editorial,
        };
        filter.validate()?;
        Ok((filter, window))
    }
}
pub(super) fn secure(value: impl IntoResponse) -> Response {
    let mut response = private_response(value, &[]);
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
}
pub(super) async fn page(
    State(state): State<Runtime>,
    headers: HeaderMap,
    query: Result<Query<Selection>, QueryRejection>,
) -> Response {
    let deadline = Instant::now() + Duration::from_millis(950);
    let auth = async {
        let token = state
            .cookies
            .session_token(&headers)
            .ok_or(StatusCode::UNAUTHORIZED)?;
        let _auth = crate::flow_navigation::admit_auth()
            .await
            .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
        let actor = state
            .accounts
            .session_actor(&session_token_digest(&token))
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
            .ok_or(StatusCode::UNAUTHORIZED)?;
        if !actor.administrator {
            return Err(StatusCode::FORBIDDEN);
        }
        Ok(())
    };
    match timeout_at(deadline, auth).await {
        Ok(Ok(())) => {}
        Ok(Err(status)) => return secure(status),
        Err(_) => return secure(StatusCode::SERVICE_UNAVAILABLE),
    }
    let Ok(Query(selection)) = query else {
        return secure(StatusCode::BAD_REQUEST);
    };
    match selection.detail_days() {
        Ok(Some(days)) if selection.view.as_deref() == Some("account-reach") => {
            return super::reach_report::page(&state, days, selection.book, deadline).await;
        }
        Ok(Some(days)) => return super::session_report::page(&state, days, deadline).await,
        Ok(None) => {}
        Err(_) => return secure(StatusCode::BAD_REQUEST),
    }
    let Some(_report) = crate::flow_navigation::admit() else {
        return secure(StatusCode::SERVICE_UNAVAILABLE);
    };
    let Ok(dataset) = selection.dataset(state.compact_only) else {
        return secure(StatusCode::BAD_REQUEST);
    };
    let Ok((filter, window)) = selection.filter() else {
        return secure(StatusCode::BAD_REQUEST);
    };
    let store = state
        .store
        .clone()
        .with_compact_reads(dataset == Some("compact"));
    // Once compact is the live source, the shared lease no longer certifies
    // old archived counts. Never claim a complete old window on that basis.
    let archived = state.compact_only && dataset == Some("legacy");
    let campaign_book = if let Some(campaign) = filter.campaign {
        let Some(guard) = state.guard.as_ref() else {
            return secure((
                StatusCode::SERVICE_UNAVAILABLE,
                super::render::page(&filter, window, None, None, None, state.queue_snapshot()),
            ));
        };
        match timeout_at(deadline, guard.campaign_book(campaign)).await {
            Ok(Ok(Some(book))) if book > 0 => Some(book),
            Ok(Ok(None)) => return secure(StatusCode::NOT_FOUND),
            _ => {
                return secure((
                    StatusCode::SERVICE_UNAVAILABLE,
                    super::render::page(&filter, window, None, None, None, state.queue_snapshot()),
                ))
            }
        }
    } else {
        None
    };
    let query = async {
        match (window, campaign_book) {
            (ReportWindow::Closed, Some(book)) if archived => store
                .report_campaign_book_closed(&filter, book)
                .await
                .map(|report| (report, None)),
            (ReportWindow::Closed, None) if archived => store
                .report_closed(&filter)
                .await
                .map(|report| (report, None)),
            (ReportWindow::Closed, Some(book)) => store
                .report_campaign_book_closed_with_health(&filter, book)
                .await
                .map(|(report, health)| (report, Some(health))),
            (ReportWindow::Closed, None) => store
                .report_closed_with_health(&filter)
                .await
                .map(|(report, health)| (report, Some(health))),
            (ReportWindow::Calendar, Some(book)) => store
                .report_campaign_book(&filter, book)
                .await
                .map(|report| (report, None)),
            (ReportWindow::Calendar, None) => {
                store.report(&filter).await.map(|report| (report, None))
            }
        }
    };
    let report = timeout_at(deadline, query).await.ok().and_then(Result::ok);
    // F determines the closed boundary and the current page. C reads only
    // these book IDs under the same whole-request deadline; its failure cannot
    // turn a missing chapter-evidence source into a zero or a global category.
    let reading = if window == ReportWindow::Closed {
        if let Some((ref report, _)) = report {
            let ids: Vec<i64> = report.rows.iter().map(|book| book.id).collect();
            let source = PgAudience::new(state.accounts.pool().clone());
            let evidence = timeout_at(
                deadline,
                source.closed_book_evidence(filter.days, report.until_epoch, &ids),
            )
            .await;
            evidence.ok().and_then(Result::ok)
        } else {
            None
        }
    } else {
        None
    };
    let shadow = match report.as_ref() {
        Some((report, _)) if dataset.is_none() && window == ReportWindow::Closed => {
            super::shadow_report::load(&state, &filter, report, deadline).await
        }
        _ => None,
    };
    secure((
        if report.is_some() {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        },
        super::render::page_with_shadow(
            &filter,
            window,
            report.as_ref().map(|r| &r.0),
            report.as_ref().and_then(|r| r.1.as_ref()),
            reading.as_ref(),
            state.queue_snapshot(),
            super::render::ReportExtras {
                dataset,
                shadow: shadow.as_ref(),
            },
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_rejects_unbounded_and_identity_fields() {
        for raw in [
            "days=0",
            "days=365",
            "surface=library",
            "source=paid",
            "campaign=-1",
            "class=unique",
            "group=genre&label=%0A",
            "reader=1",
            "days=7&days=1",
            "source=organic&campaign=1",
            "window=arbitrary",
            "dataset=union",
            "dataset=compact&dataset=legacy",
            "window=closed&window=calendar",
        ] {
            let uri = format!("/odmen/audience/exposure?{raw}").parse().unwrap();
            assert!(
                Query::<Selection>::try_from_uri(&uri)
                    .map_err(|_| ExposureError::Invalid)
                    .and_then(|Query(q)| q.filter())
                    .is_err(),
                "{raw}"
            );
        }
    }
    #[test]
    fn dataset_is_explicit_and_never_blends_sources() {
        let default = Selection::default();
        assert_eq!(default.dataset(false), Ok(None));
        assert_eq!(default.dataset(true), Ok(Some("compact")));
        let archive = Selection {
            dataset: Some("legacy".into()),
            ..Default::default()
        };
        assert_eq!(archive.dataset(true), Ok(Some("legacy")));
    }

    #[test]
    fn calendar_default_and_explicit_closed_preserve_filters() {
        for (raw, expected) in [
            ("days=7", ReportWindow::Calendar),
            ("days=7&window=calendar", ReportWindow::Calendar),
            (
                "days=7&window=closed&source=editorial&campaign=9",
                ReportWindow::Closed,
            ),
        ] {
            let uri = format!("/odmen/audience/exposure?{raw}").parse().unwrap();
            let Query(selection) = Query::<Selection>::try_from_uri(&uri).unwrap();
            let (filter, window) = selection.filter().unwrap();
            assert_eq!(window, expected);
            assert_eq!(filter.days, 7);
            if window == ReportWindow::Closed {
                assert_eq!(filter.campaign, Some(9));
                assert_eq!(filter.editorial, Some(true));
            }
        }
    }
}
