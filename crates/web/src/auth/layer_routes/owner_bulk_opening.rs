//! H-04/ENOT: reviewed paid-to-free opening configuration, not execution.
use super::{
    deny,
    owner_bulk_plan::{page, parse_ids, valid_key, Plan, ReviewedPlans},
    session_user, AuthState,
};
use crate::{auth::author_opening_settings, pages};
use axum::{
    extract::{DefaultBodyLimit, Form, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::post,
    Router,
};
use serde::Deserialize;
use std::{fmt::Write, time::Instant};
use tor_accounts::services::security::{generate_session_token, session_token_digest};
use tor_books::{
    repositories::postgres::{PaidOpeningWrite, MAX_OWNER_OPENING_BATCH},
    services::{
        authoring::AuthorError,
        owned_book_list::{resolve_owned_book_selection, OwnedBookSelectionMode},
    },
};

pub(in crate::auth) type OwnerOpeningPlans =
    ReviewedPlans<(PaidOpeningWrite, Option<i64>), (i64, (i64, i64))>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpeningBatchForm {
    action: String,
    csrf_token: String,
    snapshot: Option<String>,
    mode: Option<String>,
    ids: Option<String>,
    opening_mode: Option<String>,
    enabled: Option<String>,
    chapters_per_slot: Option<i32>,
    interval_days: Option<i32>,
    moscow_time: Option<String>,
    configured_cap: Option<i32>,
    plan: Option<String>,
}

impl OpeningBatchForm {
    fn has_settings(&self) -> bool {
        self.opening_mode.is_some()
            || self.enabled.is_some()
            || self.chapters_per_slot.is_some()
            || self.interval_days.is_some()
            || self.moscow_time.is_some()
            || self.configured_cap.is_some()
    }

    fn selection(&self) -> Result<PaidOpeningWrite, AuthorError> {
        author_opening_settings::reviewed_selection(
            self.opening_mode.as_deref().ok_or(AuthorError::Invalid)?,
            self.enabled.as_deref(),
            self.chapters_per_slot.ok_or(AuthorError::Invalid)?,
            self.interval_days.ok_or(AuthorError::Invalid)?,
            self.moscow_time.as_deref().ok_or(AuthorError::Invalid)?,
            self.configured_cap.ok_or(AuthorError::Invalid)?,
        )
    }
}

pub(super) fn routes() -> Router<AuthState> {
    Router::new().route(
        "/me/books/bulk-opening",
        post(submit).layer(DefaultBodyLimit::max(400 * 1024)),
    )
}

async fn submit(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Form(form): Form<OpeningBatchForm>,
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
            || form.has_settings()
        {
            return deny(StatusCode::BAD_REQUEST);
        }
        let Some(key) = form.plan.as_deref().filter(|key| valid_key(key)) else {
            return deny(StatusCode::BAD_REQUEST);
        };
        let plan = match state.owner_opening_plans.take(actor, &digest, key, now) {
            Ok(Some(plan)) => plan,
            Ok(None) => return expired(),
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        };
        let mut success = 0;
        let mut skipped = plan.skipped;
        let mut failed = 0;
        for (book, expected) in plan.changes {
            match state
                .authoring
                .apply_reviewed_paid_opening(
                    actor,
                    &digest,
                    book,
                    expected,
                    plan.change.0,
                    plan.change.1,
                )
                .await
            {
                Ok(_) => success += 1,
                Err(
                    AuthorError::Missing
                    | AuthorError::Forbidden
                    | AuthorError::Conflict
                    | AuthorError::Invalid,
                ) => skipped += 1,
                Err(AuthorError::Unavailable) => failed += 1,
            }
        }
        return page(
            "Результат изменения автооткрытия",
            &format!("<p>Успешно: {success}. Пропущено: {skipped}. Ошибок: {failed}.</p><p>Изменены только настройки. Главы, приобретения и остатки лимитов не менялись этой операцией.</p>"),
            StatusCode::OK,
            &[],
        );
    }
    if !matches!(form.action.as_str(), "choose" | "preview")
        || form.plan.is_some()
        || (form.action == "choose" && form.has_settings())
    {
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
    let Some(ids) = form.ids.as_deref().and_then(parse_ids) else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let order = match state
        .owner_snapshots
        .find(actor, &digest, Some(snapshot), None, now)
    {
        Ok(Some(order)) => order,
        Ok(None) => return expired(),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let Some(selected) = resolve_owned_book_selection(&order.bulk_ids, mode, &ids) else {
        return deny(StatusCode::BAD_REQUEST);
    };
    if selected.is_empty() || selected.len() > MAX_OWNER_OPENING_BATCH {
        return page(
            "Выберите от 1 до 100 книг",
            "<p>Предел первой версии массовой команды — 100 книг за подтверждение.</p>",
            StatusCode::BAD_REQUEST,
            &[],
        );
    }
    let preview = match state
        .authoring
        .preview_owned_paid_opening_batch(actor, &digest, &selected)
        .await
    {
        Ok(preview) => preview,
        Err(AuthorError::Invalid) => return deny(StatusCode::BAD_REQUEST),
        Err(AuthorError::Missing | AuthorError::Forbidden) => return deny(StatusCode::FORBIDDEN),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let template = pages::escape_html(&author_opening_settings::template_summary(preview.author));
    if form.action == "choose" {
        let ids = selected
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let fields = author_opening_settings::cadence_fields(
            "bulk-opening",
            author_opening_settings::DEFAULT,
        );
        let inherit_disabled = if preview.author.is_some() {
            ""
        } else {
            " disabled"
        };
        let body = format!(
            r#"<p>Выбрано книг: {}. {template}</p>
<form class="auth-form" method="post" action="/me/books/bulk-opening">
<input type="hidden" name="action" value="preview"><input type="hidden" name="csrf_token" value="{}">
<input type="hidden" name="snapshot" value="{}"><input type="hidden" name="mode" value="explicit">
<input type="hidden" name="ids" value="{}">
<label>Режим <select name="opening_mode"><option value="off">Выключено</option>
<option value="inherit"{inherit_disabled}>Наследовать шаблон автора</option>
<option value="override">Собственные настройки книг</option></select></label>
<p>Поля ниже применяются только в собственном режиме. Это изменение конфигурации, не запуск обработчика.</p>
{fields}<button class="ui-button" type="submit">Предпросмотр</button></form>"#,
            selected.len(),
            pages::escape_html(&form.csrf_token),
            pages::escape_html(snapshot),
            pages::escape_html(&ids),
        );
        return page("Настроить автооткрытие книг", &body, StatusCode::OK, &[]);
    }
    let Ok(selection) = form.selection() else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let account_revision = if selection == PaidOpeningWrite::Inherit {
        let Some((revision, _)) = preview.author else {
            return page(
                "Шаблон автора не задан",
                "<p>Сначала сохраните шаблон автооткрытия в настройках автора.</p>",
                StatusCode::CONFLICT,
                &[],
            );
        };
        Some(revision)
    } else {
        None
    };
    let mut changes = Vec::new();
    let mut list = String::new();
    for row in preview.books {
        if row.selection == selection {
            continue;
        }
        changes.push((row.id, (row.ownership_revision, row.revision)));
        write!(
            list,
            "<li>{}: {} → {}</li>",
            pages::escape_html(&row.title),
            pages::escape_html(&label(row.selection)),
            pages::escape_html(&label(selection))
        )
        .expect("String");
    }
    let count = changes.len();
    let skipped = selected.len() - count;
    let mut body = format!(
        "<p>Будет изменено: {count}. Пропущено: {skipped} (совпадающая настройка или недоступная книга).</p><p>{template}</p><p>Настройка не открывает главы непосредственно, не пополняет израсходованный лимит и не изменяет историю покупок.</p><ul>{list}</ul>"
    );
    if count > 0 {
        let key = generate_session_token();
        if state
            .owner_opening_plans
            .insert(Plan {
                key: key.clone(),
                actor,
                digest,
                created: now,
                change: (selection, account_revision),
                changes,
                skipped,
            })
            .is_err()
        {
            return deny(StatusCode::SERVICE_UNAVAILABLE);
        }
        write!(body, r#"<form method="post" action="/me/books/bulk-opening"><input type="hidden" name="action" value="apply"><input type="hidden" name="csrf_token" value="{}"><input type="hidden" name="plan" value="{}"><button class="ui-button" type="submit">Подтвердить изменение {count} книг</button></form>"#,
            pages::escape_html(&form.csrf_token), pages::escape_html(&key)).expect("String");
    }
    page("Предпросмотр автооткрытия", &body, StatusCode::OK, &[])
}

fn label(selection: PaidOpeningWrite) -> String {
    match selection {
        PaidOpeningWrite::Off => "Выключено".to_owned(),
        PaidOpeningWrite::Inherit => "Шаблон автора".to_owned(),
        PaidOpeningWrite::Override(c) => format!(
            "{}; глав за запуск: {}; каждые {} дн.; {:02}:{:02} МСК; исходный лимит: {}",
            if c.enabled {
                "Разрешено настройкой"
            } else {
                "Выключено настройкой"
            },
            c.chapters_per_slot,
            c.interval_days,
            c.moscow_minute / 60,
            c.moscow_minute % 60,
            c.configured_cap
        ),
    }
}

fn expired() -> Response {
    page(
        "Предпросмотр или список устарел",
        "<p>Обновите список и повторите выбор.</p>",
        StatusCode::CONFLICT,
        &[],
    )
}
