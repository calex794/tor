//! On-site notifications: session scope, no-store responses, CSRF on read actions.
use super::{deny, session_user, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{Form, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
    routing::{get, post},
    Router,
};
use serde::Deserialize;
use std::{collections::HashMap, fmt::Write};
use tor_social::repositories::notifications::{DailyChapterDigestEntry, PgNotifications};

pub(super) fn router() -> Router<AuthState> {
    Router::new()
        .route("/notifications", get(page))
        .route("/notifications/{id}/read", post(mark_one))
        .route("/notifications/read-all", post(mark_all))
        .route("/notifications/preferences", post(save_preferences))
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NotificationQuery {
    before: Option<i64>,
    tab: Option<String>,
    notice: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReadForm {
    csrf_token: String,
    next: Option<String>,
}

fn csrf(state: &AuthState, headers: &HeaderMap, token: &str) -> Result<(), StatusCode> {
    if !state.cookies.same_origin(headers) || !state.cookies.valid_csrf(headers, token) {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(())
}

/// Redirect only to a local page. The form's `next` is not an authority:
/// it is advisory, never a user identity or an ACL bypass.
fn safe_next_url(raw: Option<&str>) -> &str {
    let Some(raw) = raw else {
        return "/notifications";
    };
    let next = raw.trim();
    if next.is_empty()
        || next.len() > 1024
        || !next.starts_with('/')
        || next.starts_with("//")
        || next.contains('\\')
        || !next.is_ascii()
        || next
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte == b' ')
    {
        return "/notifications";
    }
    let path = next.split(['?', '#']).next().unwrap_or("");
    if path == "/api"
        || path.starts_with("/api/")
        || path
            .split('/')
            .any(|segment| segment == "." || segment == "..")
    {
        return "/notifications";
    }
    next
}

/// Summary of already-visible release facts. Never read or mirror a
/// notification body, raw chapter text, hidden book or recipient identity.
fn render_previous_day_digest(
    entries: &[DailyChapterDigestEntry],
    csrf: &str,
) -> axum::response::Html<String> {
    let mut cards = String::new();
    for row in entries.iter().take(50) {
        write!(
            cards,
            "<article class=\"me-now-card\" data-digest-notification-id=\"{}\">\
             <a href=\"/reader/{}\">Новая глава в книге «{}»</a>\
             <time>{} UTC</time></article>",
            row.notification_id,
            row.chapter_id,
            pages::escape_html(&row.book_title),
            pages::escape_html(&row.released_utc)
        )
        .expect("bounded release digest HTML");
    }
    if cards.is_empty() {
        cards.push_str("<p>За предыдущие завершённые сутки доступных выпусков нет.</p>");
    }
    if entries.len() > 50 {
        cards.push_str("<p>Показаны последние 50 выпусков. Остальные доступны в уведомлениях.</p>");
    }
    let body = format!(
        "<header class=\"ui-page-header\"><h1>Сводка новых глав за вчера (UTC)</h1></header>\
         <p>Сводка составлена по уже доставленным вам уведомлениям за предыдущие\
         завершённые сутки UTC. При открытии действующие права проверяются снова.\
         Здесь нет текстов глав, комментариев и сообщений.</p>\
         <p>Это просмотр внутри сайта, не отправка письма или сообщения.\
         <a href=\"/me/notification-settings\">Настройки будущей внешней доставки</a>\
         не меняют доступ к этой странице.</p>\
         <nav><a href=\"/notifications\">Все уведомления</a>\
         · <a href=\"/me/inbox\">Обсуждения</a></nav>\
         <section class=\"me-section\" aria-label=\"Вчерашние выпуски\">{cards}</section>"
    );
    pages::private_account_layout(
        "Дайджест новых глав",
        "Личная сводка опубликованных глав.",
        &pages::account_workspace("/notifications", csrf, "notifications-page", &body),
    )
}

pub(super) async fn page(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Query(query): Query<NotificationQuery>,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    };
    // Only allow known source tabs; never interpolate raw user input into HTML.
    let requested_tab = query
        .tab
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let tab = match requested_tab.as_str() {
        "releases" => "releases",
        "revisions" => "revisions",
        "system" => "system",
        "discussions" => "discussions",
        "digest" => "digest",
        _ => "notifications",
    };
    // E-03 already owns the actor-scoped discussion Inbox; do not duplicate
    // its read/unread state in the mail notification projection.
    if tab == "discussions" {
        return private_response(Redirect::to("/me/inbox"), &[]);
    }
    let store = PgNotifications::new(state.accounts.pool().clone());
    if tab == "digest" {
        let entries = match store.previous_day_chapter_digest(actor, 51).await {
            Ok(entries) => entries,
            Err(e) => return deny(super::mail::status(e)),
        };
        let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
        return private_response(render_previous_day_digest(&entries, &csrf), &cookies);
    }
    let rows = match store.list_section(actor, query.before, 50, tab).await {
        Ok(rows) => rows,
        Err(e) => return deny(super::mail::status(e)),
    };
    let preferences = match store.preferences(actor).await {
        Ok(preferences) => preferences,
        Err(e) => return deny(super::mail::status(e)),
    };
    let (csrf_token, cookies) = state.cookies.csrf_for_page(&headers);
    let account_nav = pages::account_navigation("/notifications", &csrf_token);
    let csrf_token = pages::escape_html(&csrf_token);
    let mut tab_links = String::new();
    for (value, label, href) in [
        ("notifications", "Все", "/notifications"),
        ("discussions", "Обсуждения", "/me/inbox"),
        ("releases", "Релизы", "/notifications?tab=releases"),
        ("revisions", "Обновились", "/notifications?tab=revisions"),
        ("digest", "Сводка за вчера", "/notifications?tab=digest"),
        ("system", "Система", "/notifications?tab=system"),
    ] {
        let active = if value == tab { " is-active" } else { "" };
        let current = if value == tab {
            " aria-current=\"page\""
        } else {
            ""
        };
        write!(
            tab_links,
            "<a class=\"notifications-tab{active}\" href=\"{href}\"{current}>{label}</a>"
        )
        .expect("notification tab");
    }
    let mut cards = String::new();
    if query.before.is_none() && matches!(tab, "notifications" | "system") {
        use super::book_ownership_finance::invitations;
        match invitations::inbox(&state, actor, &csrf_token).await {
            Ok(incoming) => cards.push_str(&incoming),
            Err(status) => return deny(status),
        }
    }
    for row in &rows {
        let status = if row.is_read {
            "Прочитано"
        } else {
            "Не прочитано"
        };
        let state_class = if row.is_read { " is-read" } else { "" };
        write!(
            cards,
            r#"<article class="notification-card{state_class}" data-notification-id="{}" data-notification-kind="{}">
               <div class="notification-card__content">
                 <div class="notification-card__heading"><strong>{}</strong><span class="notification-card__status">{status}</span></div>
                 <p>{}</p><time>{}</time>
               </div>"#,
            row.id,
            pages::escape_html(&row.kind),
            pages::escape_html(&row.title),
            pages::escape_html(&row.body),
            pages::escape_html(&row.created_at),
        ).expect("notification markup");
        write!(
            cards,
            "<form class=\"notification-card__action\" method=\"post\" action=\"/notifications/{}/read\"><input type=\"hidden\" name=\"csrf_token\" value=\"{}\"><input type=\"hidden\" name=\"next\" value=\"{}\"><button class=\"ui-button ui-button--ghost ui-button--small\" type=\"submit\">Открыть</button></form>",
            row.id, csrf_token, pages::escape_html(&row.url),
        ).expect("notification open form");
        cards.push_str("</article>");
    }
    if cards.is_empty() {
        let empty = if tab == "revisions" {
            "Пока нет уведомлений об обновлённых главах."
        } else if tab == "releases" {
            "Пока нет уведомлений о релизах."
        } else if tab == "system" {
            "Системных уведомлений пока нет."
        } else {
            "Уведомлений пока нет."
        };
        write!(
            cards,
            "<div class=\"notifications-empty-state\"><strong>{empty}</strong></div>"
        )
        .expect("notification empty state");
    }
    let older = if rows.len() == 50 {
        rows.last().map_or_else(String::new, |row| {
            format!(
                "<a class=\"ui-button ui-button--ghost\" href=\"/notifications?tab={tab}&amp;before={}\">Следующие уведомления</a>",
                row.id
            )
        })
    } else {
        String::new()
    };
    let mut preference_controls = String::new();
    for preference in &preferences {
        let checked = if preference.enabled { " checked" } else { "" };
        write!(
            preference_controls,
            r#"<label class="notifications-switch"><input class="notifications-switch__input" type="checkbox" name="pref_{}" value="on"{checked}><span class="notifications-switch__text"><strong>{}</strong><small>{}</small></span></label>"#,
            preference.kind,
            pages::escape_html(preference.label),
            pages::escape_html(preference.description),
        ).expect("notification preference control");
    }
    let settings_notice = if query.notice.as_deref() == Some("preferences_saved") {
        r#"<p class="notifications-settings-card__saved" role="status">Настройки уведомлений сохранены.</p>"#
    } else {
        ""
    };
    let settings_open = if query.notice.as_deref() == Some("preferences_saved") {
        " open"
    } else {
        ""
    };
    let preferences_section = format!(
        r#"<details class="notifications-settings-card"{settings_open}>
             <summary class="notifications-settings-card__summary"><span><strong>Настройки уведомлений</strong><small>Какие события будут попадать в колокольчик</small></span></summary>
             <div class="notifications-settings-card__body">{settings_notice}
               <form method="post" action="/notifications/preferences">
                 <input type="hidden" name="csrf_token" value="{csrf_token}">
                 <div class="notifications-preferences-grid">{preference_controls}</div>
                 <div class="notifications-settings-card__actions"><button class="ui-button ui-button--primary" type="submit">Сохранить изменения</button></div>
               </form>
             </div>
           </details>"#
    );
    // Keep the existing read-all route/form for integration checks.
    let read_all_empty = if rows.is_empty() { " is-empty" } else { "" };
    let body = format!(
        r#"<section class="me-page notifications-page"><div class="container account-layout">
           {account_nav}
           <div class="account-main">
             <header class="ui-page-header"><div class="ui-page-header__content">
               <h1 class="ui-page-header__title">Уведомления</h1>
             </div></header>
             <div class="notifications-toolbar">
               <nav class="ui-tabs notifications-tabs" aria-label="Раздел уведомлений">{tab_links}</nav>
               <form class="notifications-read-all{read_all_empty}" method="post" action="/notifications/read-all">
                 <input type="hidden" name="csrf_token" value="{csrf_token}">
                 <button class="ui-button ui-button--ghost ui-button--small" type="submit">Отметить все прочитанными</button>
               </form>
             </div>
             <section class="notifications-feed" aria-label="Список уведомлений">{cards}{older}</section>
             {preferences_section}
           </div></div></section>"#
    );
    private_response(
        pages::private_account_layout("Уведомления", "Ваши уведомления", &body),
        &cookies,
    )
}

pub(super) async fn mark_one(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<ReadForm>,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    if let Err(status) = csrf(&state, &headers, &form.csrf_token) {
        return deny(status);
    }
    let next = safe_next_url(form.next.as_deref());
    match PgNotifications::new(state.accounts.pool().clone())
        .mark_read(actor, id)
        .await
    {
        Ok(true) => private_response(Redirect::to(next), &[]),
        Ok(false) => deny(StatusCode::NOT_FOUND),
        Err(e) => deny(super::mail::status(e)),
    }
}

pub(super) async fn mark_all(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Form(form): Form<ReadForm>,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    if let Err(status) = csrf(&state, &headers, &form.csrf_token) {
        return deny(status);
    }
    match PgNotifications::new(state.accounts.pool().clone())
        .mark_all_read(actor)
        .await
    {
        Ok(_) => private_response(Redirect::to("/notifications"), &[]),
        Err(e) => deny(super::mail::status(e)),
    }
}

pub(super) async fn save_preferences(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Form(fields): Form<HashMap<String, String>>,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    if let Err(status) = csrf(
        &state,
        &headers,
        fields.get("csrf_token").map_or("", String::as_str),
    ) {
        return deny(status);
    }
    // Unique pref_* names avoid repeated-key form-map ambiguity.
    // Unknown kinds and user IDs from the body are not authoritative.
    let enabled_kinds: Vec<String> = fields
        .iter()
        .filter_map(|(key, value)| {
            if value == "on" {
                key.strip_prefix("pref_").map(str::to_owned)
            } else {
                None
            }
        })
        .collect();
    match PgNotifications::new(state.accounts.pool().clone())
        .set_preferences(actor, &enabled_kinds)
        .await
    {
        Ok(()) => private_response(Redirect::to("/notifications?notice=preferences_saved"), &[]),
        Err(e) => deny(super::mail::status(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::{render_previous_day_digest, safe_next_url, DailyChapterDigestEntry};

    #[test]
    fn s018_digest_escapes_private_titles_and_never_embeds_payload() {
        let entries = vec![DailyChapterDigestEntry {
            notification_id: 26,
            chapter_id: 17,
            book_title: "<img src=x onerror=alert(1)>".to_owned(),
            released_utc: "2026-11-08 17:02".to_owned(),
        }];
        let html = render_previous_day_digest(&entries, "csrf").0;
        assert!(html.contains("href=\"/reader/17\""));
        assert!(html.contains("data-digest-notification-id=\"26\""));
        assert!(html.contains("&lt;img src=x onerror=alert(1)&gt;"));
        assert!(!html.contains("<img"));
        assert!(html.contains("внутри сайта"));
        assert!(!html.contains("name=\"body\""));
        let trusted = r#"<script src="/assets/appearance.js"></script>"#;
        assert_eq!(html.matches(trusted).count(), 1);
        assert!(!html.replacen(trusted, "", 1).contains("<script"));
        let empty = render_previous_day_digest(&[], "csrf").0;
        assert!(empty.contains("доступных выпусков нет"));
    }

    #[test]
    fn e08_source_notification_next_is_local_and_bounded() {
        for input in [
            None,
            Some(""),
            Some("https://attacker.invalid/steal"),
            Some("//attacker.invalid"),
            Some("/\\attacker.invalid"),
            Some("/api"),
            Some("/api/v1/me"),
            Some("/api?filter=1"),
            Some("/../mail/1"),
            Some("/mail/./1"),
            Some("/mail/1\\other"),
            Some("/mail/1\r\nLocation: https://attacker.invalid"),
            Some("/mail/1 raw"),
        ] {
            assert_eq!(safe_next_url(input), "/notifications", "{input:?}");
        }
        for valid in [
            "/mail/123",
            "/users/Mail%20reader%201",
            "/books/123#book-comments",
            "/notifications?tab=system",
        ] {
            assert_eq!(safe_next_url(Some(valid)), valid);
        }
        let too_long = format!("/{}", "x".repeat(1025));
        assert_eq!(safe_next_url(Some(&too_long)), "/notifications");
    }
}
