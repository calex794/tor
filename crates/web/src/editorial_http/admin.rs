use super::{administrator, render, secure, status, Runtime, PATH};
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
use tor_ads::{
    domain::editorial::{Action, CampaignBookLookup, CampaignBookMatches, CampaignFilter, CampaignSpec, Command},
    services::editorial::Editorial,
};

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PageQuery {
    after: Option<String>,
    changed: Option<String>,
    status: Option<String>,
    book_id: Option<String>,
    book_search: Option<String>,
    create_book: Option<String>,
}
fn positive(value: &str) -> Result<i64, StatusCode> {
    if value.is_empty() || value.starts_with('0') || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(StatusCode::BAD_REQUEST);
    }
    value
        .parse::<i64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or(StatusCode::BAD_REQUEST)
}
fn book_lookup(raw: &str) -> Result<CampaignBookLookup<'_>, StatusCode> {
    let value = raw.trim();
    let lookup = if value.bytes().all(|byte| byte.is_ascii_digit()) {
        CampaignBookLookup::Id(positive(value)?)
    } else {
        CampaignBookLookup::Title(value)
    };
    lookup.validate().map_err(|_| StatusCode::BAD_REQUEST)?;
    Ok(lookup)
}

impl PageQuery {
    fn filter(&self) -> Result<CampaignFilter<'_>, StatusCode> {
        let filter = CampaignFilter {
            after: self.after.as_deref().map(positive).transpose()?,
            status: match self.status.as_deref() {
                None | Some("all") => None,
                Some(value) => Some(value),
            },
            book_id: match self.book_id.as_deref().map(str::trim) {
                None | Some("") => None,
                Some(value) => Some(positive(value)?),
            },
        };
        filter.validate().map_err(|_| StatusCode::BAD_REQUEST)?;
        Ok(filter)
    }
}

pub(super) async fn page(
    State(state): State<Runtime>,
    headers: HeaderMap,
    query: Result<Query<PageQuery>, QueryRejection>,
) -> Response {
    let operation = async {
        administrator(&state, &headers).await?;
        let Query(query) = query.map_err(|_| StatusCode::BAD_REQUEST)?;
        let filter = query.filter()?;
        let changed = query.changed.as_deref().map(positive).transpose()?;
        if query.create_book.is_some() && query.book_search.is_some() {
            return Err(StatusCode::BAD_REQUEST);
        }
        let selected = query.create_book.as_deref().map(positive).transpose()?;
        let term = query.book_search.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let lookup = match selected {
            Some(id) => Some(CampaignBookLookup::Id(id)),
            None => term.map(book_lookup).transpose()?,
        };
        let mut matches = CampaignBookMatches::default();
        if let Some(lookup) = lookup {
            matches = state.store.campaign_books(lookup).await.map_err(status)?;
        }
        if selected.is_some() && matches.items.is_empty() {
            return Err(StatusCode::NOT_FOUND);
        }
        let report = Editorial::new(&state.store)
            .filtered_campaigns(filter)
            .await
            .map_err(status)?;
        administrator(&state, &headers).await?;
        let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
        let picker = render::BookPicker {
            term,
            selected: selected.and_then(|_| matches.items.first()),
            matches: &matches,
        };
        Ok::<_, StatusCode>(secure(
            render::page(&report, &csrf, state.enabled, changed, filter, picker),
            &cookies,
        ))
    };
    match tokio::time::timeout(Duration::from_millis(950), operation).await {
        Ok(Ok(response)) => response,
        Ok(Err(code)) => secure(code, &[]),
        Err(_) => secure(StatusCode::SERVICE_UNAVAILABLE, &[]),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CommandForm {
    csrf_token: String,
    command_key: String,
    action: Action,
    campaign_id: Option<String>,
    expected_revision: i64,
    book_id: Option<String>,
    slot: Option<String>,
    starts_at: Option<String>,
    ends_at: Option<String>,
    starts_at_utc: Option<String>,
    ends_at_utc: Option<String>,
    starts_at_msk: Option<String>,
    ends_at_msk: Option<String>,
    priority: Option<i16>,
    daily_view_target: Option<String>,
}
// HTML datetime-local has no offset. Interpret it only through the explicit
// UTC/MSK field names; the existing RFC3339 representation is still accepted.
fn utc_input(value: &str) -> Result<String, StatusCode> {
    if !matches!(value.len(), 16 | 19)
        || !value.bytes().enumerate().all(|(index, byte)| match index {
            4 | 7 => byte == b'-',
            10 => byte == b'T',
            13 | 16 => byte == b':',
            _ => byte.is_ascii_digit(),
        })
    {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    Ok(if value.len() == 16 {
        format!("{value}:00Z")
    } else {
        format!("{value}Z")
    })
}

fn msk_input(value: &str) -> Result<String, StatusCode> {
    let utc_shaped = utc_input(value)?;
    let local = utc_shaped
        .strip_suffix('Z')
        .ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
    Ok(format!("{local}+03:00"))
}

fn optional_target(value: Option<&str>) -> Result<Option<i64>, StatusCode> {
    match value {
        None | Some("") => Ok(None),
        Some(value) => positive(value)
            .map(Some)
            .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY),
    }
}

impl CommandForm {
    fn schedule(&self) -> Result<(String, String), StatusCode> {
        match (
            self.starts_at.as_ref(),
            self.ends_at.as_ref(),
            self.starts_at_utc.as_deref(),
            self.ends_at_utc.as_deref(),
            self.starts_at_msk.as_deref(),
            self.ends_at_msk.as_deref(),
        ) {
            (Some(start), Some(end), None, None, None, None) => {
                Ok((start.clone(), end.clone()))
            }
            (None, None, Some(start), Some(end), None, None) => {
                Ok((utc_input(start)?, utc_input(end)?))
            }
            (None, None, None, None, Some(start), Some(end)) => {
                Ok((msk_input(start)?, msk_input(end)?))
            }
            _ => Err(StatusCode::UNPROCESSABLE_ENTITY),
        }
    }

    fn command(&self) -> Result<Command, StatusCode> {
        let details = if matches!(self.action, Action::Create | Action::Update) {
            let (starts_at, ends_at) = self.schedule()?;
            Some(CampaignSpec {
                book_id: positive(
                    self.book_id
                        .as_deref()
                        .ok_or(StatusCode::UNPROCESSABLE_ENTITY)?,
                )?,
                slot: self
                    .slot
                    .as_deref()
                    .ok_or(StatusCode::UNPROCESSABLE_ENTITY)?
                    .parse()
                    .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?,
                starts_at,
                ends_at,
                priority: self.priority.ok_or(StatusCode::UNPROCESSABLE_ENTITY)?,
                daily_view_target: optional_target(self.daily_view_target.as_deref())?,
            })
        } else {
            if self.book_id.is_some()
                || self.slot.is_some()
                || self.starts_at.is_some()
                || self.ends_at.is_some()
                || self.starts_at_utc.is_some()
                || self.ends_at_utc.is_some()
                || self.starts_at_msk.is_some()
                || self.ends_at_msk.is_some()
                || self.priority.is_some()
                || self.daily_view_target.is_some()
            {
                return Err(StatusCode::UNPROCESSABLE_ENTITY);
            }
            None
        };
        Ok(Command {
            action: self.action,
            campaign_id: self.campaign_id.as_deref().map(positive).transpose()?,
            expected_revision: self.expected_revision,
            details,
        })
    }
}
pub(super) async fn submit(
    State(state): State<Runtime>,
    headers: HeaderMap,
    form: Result<Form<CommandForm>, FormRejection>,
) -> Response {
    let started = std::time::Instant::now();
    let mut phase = "authorization";
    let operation = async {
        let actor = administrator(&state, &headers).await?;
        phase = "validation";
        let Form(form) = form.map_err(|error| error.status())?;
        if !state.cookies.same_origin(&headers)
            || !state.cookies.valid_csrf(&headers, &form.csrf_token)
        {
            return Err(StatusCode::FORBIDDEN);
        }
        let command = form.command()?;
        phase = "mutation";
        let receipt = Editorial::new(&state.store)
            .execute(&actor, &form.command_key, &command)
            .await
            .map_err(status)?;
        Ok::<_, StatusCode>(secure(
            Redirect::to(&format!("{PATH}?changed={}", receipt.campaign_id)),
            &[],
        ))
    };
    match tokio::time::timeout(Duration::from_millis(950), operation).await {
        Ok(Ok(response)) => response,
        Ok(Err(code)) => {
            if cfg!(debug_assertions) && code == StatusCode::SERVICE_UNAVAILABLE {
                eprintln!(
                    "TOR_EDITORIAL_SUBMIT_UNAVAILABLE stage={phase} outcome=unavailable elapsed_ms={}",
                    started.elapsed().as_millis()
                );
            }
            secure(code, &[])
        }
        Err(_) => {
            if cfg!(debug_assertions) {
                eprintln!(
                    "TOR_EDITORIAL_SUBMIT_UNAVAILABLE stage={phase} outcome=deadline elapsed_ms={}",
                    started.elapsed().as_millis()
                );
            }
            secure(StatusCode::SERVICE_UNAVAILABLE, &[])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_utc_fields_preserve_second_precision_and_reject_offsets() {
        assert_eq!(
            utc_input("2026-11-11T12:34").unwrap(),
            "2026-11-11T12:34:00Z"
        );
        assert_eq!(
            utc_input("2026-11-11T12:34:56").unwrap(),
            "2026-11-11T12:34:56Z"
        );
        for bad in [
            "",
            "2026-11-11T12:34Z",
            "2026-11-11T12:34+03:00",
            "2026-11-11 12:34",
            "2026-11-11T12:34:56.1",
        ] {
            assert_eq!(utc_input(bad), Err(StatusCode::UNPROCESSABLE_ENTITY));
        }
    }

    #[test]
    fn moscow_input_preserves_seconds_and_normalizes_to_same_instant() {
        use time::{OffsetDateTime, format_description::well_known::Rfc3339};
        assert_eq!(
            msk_input("2027-01-02T02:59:59").unwrap(),
            "2027-01-02T02:59:59+03:00"
        );
        let value = msk_input("2027-01-02T00:01").unwrap();
        assert_eq!(
            OffsetDateTime::parse(&value, &Rfc3339).unwrap(),
            OffsetDateTime::parse("2027-01-01T21:01:00Z", &Rfc3339).unwrap()
        );
        assert!(msk_input("2027-01-02T02:59:59Z").is_err());
        assert!(msk_input("2027-01-02T02:59:59+03:00").is_err());
    }

    #[test]
    fn book_lookup_is_literal_and_bounded() {
        assert_eq!(book_lookup(" 42 "), Ok(CampaignBookLookup::Id(42)));
        assert_eq!(
            book_lookup("  Книга_%  "),
            Ok(CampaignBookLookup::Title("Книга_%"))
        );
        for value in ["", "0", "01", "9223372036854775808", "a", "a\nb"] {
            assert!(book_lookup(value).is_err());
        }
        assert!(book_lookup(&"x".repeat(101)).is_err());
    }

    #[test]
    fn query_rejects_unknown_status_and_nonpositive_ids() {
        let query = PageQuery {
            status: Some("active".into()),
            book_id: Some("123".into()),
            ..Default::default()
        };
        let filter = query.filter().unwrap();
        assert_eq!(filter.status, Some("active"));
        assert_eq!(filter.book_id, Some(123));
        assert!(PageQuery {
            status: Some("invalid".into()),
            ..Default::default()
        }.filter().is_err());
        assert!(PageQuery {
            book_id: Some("0".into()),
            ..Default::default()
        }.filter().is_err());
    }

    #[test]
    fn optional_target_accepts_blank_or_positive_canonical_integer() {
        assert_eq!(optional_target(None), Ok(None));
        assert_eq!(optional_target(Some("")), Ok(None));
        assert_eq!(optional_target(Some("500")), Ok(Some(500)));
        for bad in ["0", "-1", "0500", "1.5", "1e3", "9223372036854775808"] {
            assert_eq!(
                optional_target(Some(bad)),
                Err(StatusCode::UNPROCESSABLE_ENTITY)
            );
        }
    }

    #[test]
    fn administrative_ids_are_bounded_and_canonical() {
        for bad in ["", "0", "01", "-1", "1e3", "9223372036854775808"] {
            assert!(positive(bad).is_err());
        }
        assert_eq!(positive("42"), Ok(42));
    }
}
