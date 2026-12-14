//! HOME-05F3: protected native forms for staged home showcase policy revisions.
mod render;
use super::{administrator, secure, status, Runtime};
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
    domain::home_policy::{HomePolicy, HomePolicyChange, HomePolicyCommand},
    services::home_policy::HomePolicies,
};

pub(super) const HOME_POLICY_PATH: &str = "/odmen/promotion/home";
const BUDGET: Duration = Duration::from_millis(950);

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HistoryQuery {
    before: Option<i64>,
}

pub(super) async fn page(
    State(state): State<Runtime>,
    headers: HeaderMap,
    query: Result<Query<HistoryQuery>, QueryRejection>,
) -> Response {
    let operation = async {
        administrator(&state, &headers).await?;
        let Query(query) = query.map_err(|_| StatusCode::BAD_REQUEST)?;
        let report = HomePolicies::new(&state.store)
            .page(query.before)
            .await
            .map_err(status)?;
        administrator(&state, &headers).await?;
        let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
        Ok::<_, StatusCode>(secure(
            render::page(&report, &csrf, super::home_policy_enabled(), state.enabled),
            &cookies,
        ))
    };
    match tokio::time::timeout(BUDGET, operation).await {
        Ok(Ok(response)) => response,
        Ok(Err(code)) => secure(code, &[]),
        Err(_) => secure(StatusCode::SERVICE_UNAVAILABLE, &[]),
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Replace,
    Restore,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PolicyForm {
    csrf_token: String,
    command_key: String,
    expected_revision: i64,
    action: Action,
    slots: Option<u32>,
    editorial_limit: Option<u32>,
    personalization_percent: Option<u32>,
    owner_percent: Option<u32>,
    minimum_organic_slots: Option<u32>,
    restore_revision: Option<i64>,
}

impl PolicyForm {
    fn command(&self) -> Result<HomePolicyCommand, StatusCode> {
        let invalid = StatusCode::UNPROCESSABLE_ENTITY;
        let change = match (
            self.action,
            self.slots,
            self.editorial_limit,
            self.personalization_percent,
            self.owner_percent,
            self.minimum_organic_slots,
            self.restore_revision,
        ) {
            (
                Action::Replace,
                Some(slots),
                Some(promo),
                Some(personal),
                Some(owner),
                Some(organic),
                None,
            ) => HomePolicyChange::Replace(
                HomePolicy::new(slots, promo, personal, owner, organic).map_err(|_| invalid)?,
            ),
            (Action::Restore, None, None, None, None, None, Some(revision)) => {
                HomePolicyChange::Restore { revision }
            }
            _ => return Err(invalid),
        };
        let command = HomePolicyCommand {
            expected_revision: self.expected_revision,
            change,
        };
        if !command.valid() {
            return Err(invalid);
        }
        Ok(command)
    }
}

pub(super) async fn submit(
    State(state): State<Runtime>,
    headers: HeaderMap,
    form: Result<Form<PolicyForm>, FormRejection>,
) -> Response {
    let operation = async {
        let actor = administrator(&state, &headers).await?;
        let Form(form) = form.map_err(|error| error.status())?;
        if !state.cookies.same_origin(&headers)
            || !state.cookies.valid_csrf(&headers, &form.csrf_token)
        {
            return Err(StatusCode::FORBIDDEN);
        }
        let command = form.command()?;
        HomePolicies::new(&state.store)
            .execute(&actor, &form.command_key, command)
            .await
            .map_err(status)?;
        Ok::<_, StatusCode>(secure(Redirect::to(HOME_POLICY_PATH), &[]))
    };
    match tokio::time::timeout(BUDGET, operation).await {
        Ok(Ok(response)) => response,
        Ok(Err(code @ (StatusCode::CONFLICT | StatusCode::UNPROCESSABLE_ENTITY))) => {
            secure((code, render::problem(code)), &[])
        }
        Ok(Err(code)) => secure(code, &[]),
        Err(_) => secure(StatusCode::SERVICE_UNAVAILABLE, &[]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replacement() -> PolicyForm {
        PolicyForm {
            csrf_token: String::new(),
            command_key: String::new(),
            expected_revision: 3,
            action: Action::Replace,
            slots: Some(20),
            editorial_limit: Some(5),
            personalization_percent: Some(65),
            owner_percent: Some(30),
            minimum_organic_slots: Some(15),
            restore_revision: None,
        }
    }

    #[test]
    fn native_policy_commands_reject_mixed_actions_and_bad_caps() {
        let mut form = replacement();
        assert!(form.command().is_ok());
        form.editorial_limit = Some(6);
        assert_eq!(form.command(), Err(StatusCode::UNPROCESSABLE_ENTITY));
        let mut form = replacement();
        form.restore_revision = Some(1);
        assert!(form.command().is_err());
        form.action = Action::Restore;
        assert!(form.command().is_err());
        form.slots = None;
        form.editorial_limit = None;
        form.personalization_percent = None;
        form.owner_percent = None;
        form.minimum_organic_slots = None;
        assert_eq!(
            form.command().unwrap().change,
            HomePolicyChange::Restore { revision: 1 }
        );
        form.restore_revision = Some(3);
        assert!(form.command().is_err());
    }
}
