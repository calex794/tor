//! H-04: one reviewed, one-use schedule plan per authenticated session.
use super::{deny, session_user, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{DefaultBodyLimit, Form, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::post,
    Router,
};
use serde::Deserialize;
use std::{
    collections::VecDeque,
    fmt::Write,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tor_accounts::services::security::{generate_session_token, session_token_digest};
use tor_books::{
    repositories::postgres::book_delayed_schedule::MAX_OWNER_SCHEDULE_BATCH,
    services::{
        authoring::AuthorError,
        book_delayed_schedule::OwnerScheduleChange,
        owned_book_list::{
            resolve_owned_book_selection, OwnedBookSelectionMode, MAX_OWNER_SNAPSHOT_IDS,
        },
    },
};

const TTL: Duration = Duration::from_secs(300);
const MAX_PLANS: usize = 128;

#[derive(Debug)]
struct Plan {
    key: String,
    actor: i64,
    digest: [u8; 32],
    created: Instant,
    change: OwnerScheduleChange,
    changes: Vec<(i64, i64)>,
    skipped: usize,
}

#[derive(Clone, Default)]
pub(in crate::auth) struct OwnerBulkPlans(Arc<Mutex<VecDeque<Plan>>>);

impl OwnerBulkPlans {
    fn insert(&self, plan: Plan) -> Result<(), AuthorError> {
        let mut plans = self.0.lock().map_err(|_| AuthorError::Unavailable)?;
        plans.retain(|entry| {
            plan.created.saturating_duration_since(entry.created) < TTL
                && !(entry.actor == plan.actor && entry.digest == plan.digest)
        });
        while plans.len() >= MAX_PLANS {
            plans.pop_front();
        }
        plans.push_back(plan);
        Ok(())
    }

    fn take(
        &self,
        actor: i64,
        digest: &[u8; 32],
        key: &str,
        now: Instant,
    ) -> Result<Option<Plan>, AuthorError> {
        let mut plans = self.0.lock().map_err(|_| AuthorError::Unavailable)?;
        plans.retain(|entry| now.saturating_duration_since(entry.created) < TTL);
        let index = plans
            .iter()
            .position(|entry| entry.actor == actor && &entry.digest == digest && entry.key == key);
        Ok(index.and_then(|index| plans.remove(index)))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BulkForm {
    action: String,
    csrf_token: String,
    snapshot: Option<String>,
    mode: Option<String>,
    ids: Option<String>,
    enabled: Option<String>,
    interval_days: Option<i32>,
    publication_times: Option<String>,
    plan: Option<String>,
}

pub(super) fn routes() -> Router<AuthState> {
    Router::new().route(
        "/me/books/bulk-schedule",
        post(submit).layer(DefaultBodyLimit::max(400 * 1024)),
    )
}

fn parse_ids(raw: &str) -> Option<Vec<i64>> {
    if raw.len() > MAX_OWNER_SNAPSHOT_IDS * 20 {
        return None;
    }
    if raw.is_empty() {
        return Some(Vec::new());
    }
    let ids = raw
        .split(',')
        .map(|part| {
            if part.is_empty() || part.len() > 19 || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            part.parse::<i64>().ok().filter(|id| *id > 0)
        })
        .collect::<Option<Vec<_>>>()?;
    (ids.len() <= MAX_OWNER_SNAPSHOT_IDS).then_some(ids)
}

fn schedule_change(form: &BulkForm) -> Option<OwnerScheduleChange> {
    let change = match (
        form.enabled.as_deref(),
        form.interval_days,
        form.publication_times.as_deref(),
    ) {
        (Some("1"), None, None) => OwnerScheduleChange::Toggle(true),
        (Some("0"), None, None) => OwnerScheduleChange::Toggle(false),
        (Some("cadence"), Some(interval_days), Some(raw)) if raw.len() <= 700 => {
            OwnerScheduleChange::Cadence {
                interval_days,
                publication_times: raw.split(',').map(|time| time.trim().to_owned()).collect(),
            }
        }
        _ => return None,
    };
    change.validate().ok()?;
    Some(change)
}

fn cadence_label(enabled: bool, days: i32, times: &[String]) -> String {
    let status = if enabled {
        "Включено"
    } else {
        "Выключено"
    };
    format!("{status}; каждые {days} дн.; {} МСК", times.join(", "))
}

fn valid_key(key: &str) -> bool {
    key.len() == 43
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn page(title: &str, body: &str, status: StatusCode, cookies: &[String]) -> Response {
    let title_attr = pages::escape_html(title);
    let html = format!(
        r#"<section class="section"><div class="container"><h1>{title_attr}</h1>{body}
<p><a href="/me/books">Вернуться к списку книг</a></p></div></section>"#
    );
    private_response(
        (
            status,
            pages::private_account_layout(title, "Массовое изменение расписания", &html),
        ),
        cookies,
    )
}

async fn submit(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Form(form): Form<BulkForm>,
) -> Response {
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    let now = Instant::now();
    if form.action == "apply" {
        if form.snapshot.is_some()
            || form.mode.is_some()
            || form.ids.is_some()
            || form.enabled.is_some()
            || form.interval_days.is_some()
            || form.publication_times.is_some()
        {
            return deny(StatusCode::BAD_REQUEST);
        }
        let Some(key) = form.plan.as_deref().filter(|key| valid_key(key)) else {
            return deny(StatusCode::BAD_REQUEST);
        };
        let plan = match state.owner_bulk_plans.take(actor, &digest, key, now) {
            Ok(Some(plan)) => plan,
            Ok(None) => {
                return page(
                    "Предпросмотр устарел",
                    "<p>Повторите выбор и проверку.</p>",
                    StatusCode::CONFLICT,
                    &[],
                )
            }
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        };
        let mut success = 0;
        let mut skipped = plan.skipped;
        let mut failed = 0;
        for (id, revision) in plan.changes {
            match state
                .authoring
                .apply_owner_schedule_change(actor, &digest, id, revision, &plan.change)
                .await
            {
                Ok(true) => success += 1,
                Ok(false)
                | Err(
                    AuthorError::Conflict
                    | AuthorError::Missing
                    | AuthorError::Forbidden
                    | AuthorError::Invalid,
                ) => skipped += 1,
                Err(AuthorError::Unavailable) => failed += 1,
            }
        }
        return page(
            "Результат изменения расписания",
            &format!("<p>Успешно: {success}. Пропущено: {skipped}. Ошибок: {failed}.</p><p>Пропущенные или изменившиеся книги можно проверить новым предпросмотром.</p>"),
            StatusCode::OK,
            &[],
        );
    }
    if form.action != "preview" || form.plan.is_some() {
        return deny(StatusCode::BAD_REQUEST);
    }
    let Some(snapshot) = form.snapshot.as_deref().filter(|key| valid_key(key)) else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let mode = match form.mode.as_deref() {
        Some("explicit") => OwnedBookSelectionMode::Explicit,
        Some("all_except") => OwnedBookSelectionMode::AllExcept,
        _ => return deny(StatusCode::BAD_REQUEST),
    };
    let Some(change) = schedule_change(&form) else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let Some(ids) = form.ids.as_deref().and_then(parse_ids) else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let order = match state
        .owner_snapshots
        .find(actor, &digest, Some(snapshot), None, now)
    {
        Ok(Some(order)) => order,
        Ok(None) => {
            return page(
                "Список устарел",
                "<p>Обновите список и повторите выбор.</p>",
                StatusCode::CONFLICT,
                &[],
            )
        }
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let Some(selected) = resolve_owned_book_selection(&order.ids, mode, &ids) else {
        return deny(StatusCode::BAD_REQUEST);
    };
    if selected.is_empty() {
        return deny(StatusCode::BAD_REQUEST);
    }
    if selected.len() > MAX_OWNER_SCHEDULE_BATCH {
        return page(
            "Слишком большая группа",
            "<p>Для этого первого режима выберите не более 100 книг за операцию.</p>",
            StatusCode::BAD_REQUEST,
            &[],
        );
    }
    let rows = match state
        .authoring
        .preview_owner_schedule_change(actor, &selected)
        .await
    {
        Ok(rows) => rows,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let mut changes = Vec::new();
    let mut list = String::new();
    for row in rows {
        if !row.configured || row.revision <= 0 {
            continue;
        }
        let Ok(current_times) = row.publication_times() else {
            return deny(StatusCode::SERVICE_UNAVAILABLE);
        };
        let current = (row.enabled, row.interval_days, current_times.as_slice());
        let target = change.target(current.0, current.1, current.2);
        if current != target {
            changes.push((row.id, row.revision));
            write!(
                list,
                "<li>{}: {} → {}</li>",
                pages::escape_html(&row.title),
                pages::escape_html(&cadence_label(current.0, current.1, current.2)),
                pages::escape_html(&cadence_label(target.0, target.1, target.2)),
            )
            .expect("String");
        }
    }
    let skipped = selected.len() - changes.len();
    let count = changes.len();
    let note = match &change {
        OwnerScheduleChange::Toggle(_) => "Интервал и время выпуска сохраняются. Включение разрешает дальнейшую работу фонового расписания.",
        OwnerScheduleChange::Cadence { .. } => "Включённость расписания каждой книги сохраняется. Будущие слоты пересчитываются по действующим правилам.",
    };
    let mut body = format!("<p>Будет изменено: {count}. Пропущено: {skipped} (уже нужные настройки, нет настроенных слотов или нет права).</p><p>{note} Главы не публикуются непосредственно этой командой.</p><ul>{list}</ul>");
    if !changes.is_empty() {
        let key = generate_session_token();
        let plan = Plan {
            key: key.clone(),
            actor,
            digest,
            created: now,
            change,
            changes,
            skipped,
        };
        if state.owner_bulk_plans.insert(plan).is_err() {
            return deny(StatusCode::SERVICE_UNAVAILABLE);
        }
        write!(body, r#"<form method="post" action="/me/books/bulk-schedule"><input type="hidden" name="action" value="apply"><input type="hidden" name="csrf_token" value="{}"><input type="hidden" name="plan" value="{}"><button class="ui-button" type="submit">Подтвердить изменение {count} книг</button></form>"#, pages::escape_html(&form.csrf_token), pages::escape_html(&key)).expect("String");
    }
    page("Предпросмотр расписания", &body, StatusCode::OK, &[])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plans_are_single_use_session_scoped_and_expiring() {
        let plans = OwnerBulkPlans::default();
        let now = Instant::now();
        for key in ["a", "b"] {
            plans
                .insert(Plan {
                    key: key.into(),
                    actor: 7,
                    digest: [1; 32],
                    created: now,
                    change: OwnerScheduleChange::Toggle(false),
                    changes: vec![(1, 2)],
                    skipped: 0,
                })
                .unwrap();
        }
        assert!(plans.take(7, &[1; 32], "a", now).unwrap().is_none());
        assert!(plans.take(8, &[1; 32], "b", now).unwrap().is_none());
        assert!(plans.take(7, &[2; 32], "b", now).unwrap().is_none());
        assert!(plans.take(7, &[1; 32], "b", now).unwrap().is_some());
        assert!(plans.take(7, &[1; 32], "b", now).unwrap().is_none());
        plans
            .insert(Plan {
                key: "c".into(),
                actor: 7,
                digest: [1; 32],
                created: now,
                change: OwnerScheduleChange::Toggle(true),
                changes: vec![(1, 2)],
                skipped: 0,
            })
            .unwrap();
        assert!(plans.take(7, &[1; 32], "c", now + TTL).unwrap().is_none());
    }
    #[test]
    fn ids_are_bounded_exact_positive_decimals() {
        assert_eq!(
            parse_ids("9007199254740993,9223372036854775807"),
            Some(vec![9007199254740993, 9223372036854775807])
        );
        for input in ["0", "-1", "1,", "1e3", "9223372036854775808"] {
            assert!(parse_ids(input).is_none());
        }
    }
}
