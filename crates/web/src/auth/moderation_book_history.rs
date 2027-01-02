//! One server-side moderator-only history page for all Book decisions.
use super::{deny, error_code, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::Response,
    routing::get,
    Router,
};
use serde::Deserialize;
use std::fmt::Write as _;
use tor_accounts::{
    repositories::moderation_reviewed::{ReviewedCursor, ReviewedModerationPage},
    services::security::session_token_digest,
};

pub(super) fn router() -> Router<AuthState> {
    Router::new()
        .route("/moderation/books/{id}/history", get(book_history))
        .route("/moderation/books/reviews", get(reviewed_index))
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReviewedQuery {
    kind: Option<String>,
    outcome: Option<String>,
    before: Option<String>,
}

fn read_filter<'a>(value: Option<&'a str>, allowed: &[&str]) -> Result<Option<&'a str>, ()> {
    match value {
        None | Some("") | Some("all") => Ok(None),
        Some(item) if allowed.contains(&item) => Ok(Some(item)),
        _ => Err(()),
    }
}

pub(in crate::auth) fn format_decision_time(timestamp: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp(timestamp)
        .ok()
        .and_then(|date| {
            date.format(time::macros::format_description!(
                "[day].[month].[year] [hour]:[minute]:[second]"
            ))
            .ok()
        })
        .map_or_else(
            || format!("Время Unix: {timestamp}"),
            |value| format!("{value} UTC"),
        )
}

fn format_admin_decision_time(timestamp: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp(timestamp)
        .ok()
        .and_then(|date| {
            date.to_offset(time::macros::offset!(+3))
                .format(time::macros::format_description!(
                    "[day].[month].[year] [hour]:[minute]:[second]"
                ))
                .ok()
        })
        .map_or_else(
            || format!("Время Unix: {timestamp}"),
            |value| format!("{value} МСК"),
        )
}

fn reason_markup(reason: &str) -> String {
    if reason.trim().is_empty() {
        String::new()
    } else {
        format!("<p>Причина: {}</p>", pages::escape_html(reason))
    }
}

fn reviewed_filter_options(options: &[(&str, &str)], selected_value: &str) -> String {
    let mut html = String::new();
    for &(value, label) in options {
        let selected = if selected_value == value {
            " selected"
        } else {
            ""
        };
        write!(html, "<option value=\"{value}\"{selected}>{label}</option>").expect("String");
    }
    html
}

fn render_reviewed(
    page: &ReviewedModerationPage,
    kind: Option<&str>,
    outcome: Option<&str>,
) -> String {
    let selected_kind = kind.unwrap_or("all");
    let selected_outcome = outcome.unwrap_or("all");
    let mut entries = String::new();
    for item in &page.items {
        let label = match item.cursor.kind.as_str() {
            "registration" => "Регистрация",
            "cover" => "Обложка",
            "deletion" => "Удаление",
            _ => "Неизвестный тип",
        };
        let result = if item.outcome == "approved" {
            "Одобрено"
        } else {
            "Отклонено"
        };
        let title = pages::escape_html(&item.book_title);
        let reviewer = pages::escape_html(&item.reviewer_name);
        let reason = reason_markup(&item.reason);
        write!(
            entries,
            "<li class=\"admin-record\"><strong>{label}: {result}</strong>\
             <h3><a href=\"/moderation/books/{book_id}/history\">{title} (#{book_id})</a></h3>\
             <div class=\"admin-record__meta\"><p>Модератор: {reviewer} (#{reviewer_id})</p>\
             <p>{time}</p>{reason}</div></li>",
            book_id = item.cursor.book_id,
            reviewer_id = item.reviewer_user_id,
            time = format_decision_time(item.cursor.decided_us / 1_000_000),
        )
        .expect("String");
    }
    if entries.is_empty() {
        entries.push_str(
            r#"<li class="admin-report-empty">Рассмотренных заявок по фильтру нет.</li>"#,
        );
    }
    let more = page.next_cursor.as_ref().map_or_else(String::new, |cursor| {
        format!(
            "<p><a href=\"/moderation/books/reviews?kind={selected_kind}&outcome={selected_outcome}&before={}\">\
             Следующие решения</a></p>",
            cursor.token()
        )
    });
    let kind_options = reviewed_filter_options(
        &[
            ("all", "Все типы"),
            ("registration", "Регистрация"),
            ("cover", "Обложки"),
            ("deletion", "Удаление"),
        ],
        selected_kind,
    );
    let outcome_options = reviewed_filter_options(
        &[
            ("all", "Все решения"),
            ("approved", "Одобрено"),
            ("rejected", "Отклонено"),
        ],
        selected_outcome,
    );
    let nav = pages::admin_shell::moderation_navigation(
        "/moderation/books/reviews",
        &pages::admin_shell::AttentionCounts::default(),
        false,
    );
    format!(
        "<section class=\"me-page moderation-workspace\"><div class=\"container\">\
             <h1>Рассмотренные заявки</h1>\
             {nav}\
             <p>Закрытый журнал решений модераторов сайта. \
             Это история, а не дополнительная очередь одобрения.</p>\
             <form method=\"get\" action=\"/moderation/books/reviews\" class=\"admin-report-filters\">\
             <div class=\"admin-report-field\"><label for=\"reviewed-kind\">Тип заявки</label>\
             <select class=\"ui-select\" id=\"reviewed-kind\" name=\"kind\">{kind_options}</select></div>\
             <div class=\"admin-report-field\"><label for=\"reviewed-outcome\">Результат</label>\
             <select class=\"ui-select\" id=\"reviewed-outcome\" name=\"outcome\">{outcome_options}</select></div>\
             <button class=\"ui-button\" type=\"submit\">Применить фильтры</button></form>\
             <ol class=\"admin-record-list\">{entries}</ol>{more}\
             </div></section>"
    )
}

pub(super) async fn reviewed_index(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Query(query): Query<ReviewedQuery>,
) -> Response {
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    let administrator = match state.accounts.session_actor(&digest).await {
        Ok(Some(actor)) if actor.moderator || actor.administrator => actor.administrator,
        Ok(Some(_)) => return deny(StatusCode::FORBIDDEN),
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let Ok(kind) = read_filter(
        query.kind.as_deref(),
        &["registration", "cover", "deletion"],
    ) else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let Ok(outcome) = read_filter(query.outcome.as_deref(), &["approved", "rejected"]) else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let Ok(before) = query
        .before
        .as_deref()
        .map(ReviewedCursor::parse)
        .transpose()
    else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let rows = match state
        .accounts
        .private_reviewed_moderation_decisions(&digest, kind, outcome, before.as_ref())
        .await
    {
        Ok(rows) => rows,
        Err(error) => return deny(error_code(error)),
    };
    let mut response = private_response(
        pages::admin_shell::moderation_layout(
            administrator,
            "/moderation/books/reviews",
            "Рассмотренные заявки модерации",
            "Закрытая история решений по регистрации, обложкам и удалению.",
            &render_reviewed(&rows, kind, outcome),
        ),
        &[],
    );
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
}

fn render_book_history(
    book_id: i64,
    rows: &[tor_accounts::repositories::moderation_book_history::BookModerationHistoryEntry],
    administrator: bool,
) -> String {
    let mut entries = String::new();
    for item in rows {
        let kind = match item.kind.as_str() {
            "registration" => "Регистрация",
            "cover" => "Обложка",
            "deletion" => "Удаление",
            "hold" => "Удержание",
            "visibility" => "Видимость",
            _ => "Неизвестное решение",
        };
        let outcome = match item.outcome.as_str() {
            "approved" => "Одобрено",
            "rejected" => "Отклонено",
            "held" => "Установлено",
            "released" => "Снято",
            "active" => "Активна",
            "hidden" => "Скрыта",
            "pending_moderation" => "На модерации",
            "blocked" => "Заблокирована",
            _ => "Неизвестный результат",
        };
        let reviewer = pages::escape_html(&item.reviewer_name);
        let reason =
            if matches!(item.kind.as_str(), "hold" | "visibility") && item.reason.is_empty() {
                "<p>Причина не зафиксирована</p>".to_owned()
            } else {
                reason_markup(&item.reason)
            };
        let decision_ref = pages::escape_html(&item.decision_ref);
        write!(
            entries,
            "<li class=\"admin-record\"><strong>{kind}: {outcome}</strong>\
             <div class=\"admin-record__meta\"><p>Модератор: {reviewer} (#{reviewer_id})</p>\
             <p>{timestamp} · Заявка/решение #{decision_ref}</p>{reason}</div></li>",
            reviewer_id = item.reviewer_user_id,
            timestamp = if administrator {
                format_admin_decision_time(item.decided_unix)
            } else {
                format_decision_time(item.decided_unix)
            },
        )
        .expect("String");
    }
    if entries.is_empty() {
        entries.push_str(r#"<li class="admin-report-empty">Подтверждённых решений пока нет.</li>"#);
    }
    let scope = if administrator {
        "Регистрация, обложки, удаление, видимость и удержания."
    } else {
        "Регистрация, первичная и заменённые обложки, удаление."
    };
    format!(
        "<h1>Системная история книги #{book_id}</h1>\
             <p>{scope} \
             История не влияет на права чтения и покупки.</p>\
             <ol class=\"admin-record-list\">{entries}</ol>\
             <p><a href=\"/moderation/books/registrations\">Регистрация</a> \
             · <a href=\"/moderation/covers\">Обложки</a> \
             · <a href=\"/moderation/books/deletions\">Удаление</a></p>"
    )
}

pub(super) async fn book_history(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    let administrator = match state.accounts.session_actor(&digest).await {
        Ok(Some(actor)) if actor.moderator || actor.administrator => actor.administrator,
        Ok(Some(_)) => return deny(StatusCode::FORBIDDEN),
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let rows = match state
        .accounts
        .private_book_moderation_history(&digest, id)
        .await
    {
        Ok(rows) => rows,
        Err(error) => return deny(error_code(error)),
    };
    let mut response = private_response(
        pages::admin_shell::moderation_history_layout(
            administrator,
            "/moderation/books/reviews",
            "История решений модерации",
            "Сведения доступны только модераторам сайта и администраторам.",
            &render_book_history(id, &rows, administrator),
        ),
        &[],
    );
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
}

#[cfg(test)]
mod moderation_history_tests {
    use super::*;
    use tor_accounts::repositories::moderation_book_history::BookModerationHistoryEntry;
    use tor_accounts::repositories::moderation_reviewed::ReviewedModerationDecision;

    #[test]
    fn decision_time_is_readable_utc_with_safe_fallback() {
        assert_eq!(format_decision_time(0), "01.01.1970 00:00:00 UTC");
        assert_eq!(
            format_decision_time(i64::MAX),
            format!("Время Unix: {}", i64::MAX)
        );
    }

    #[test]
    fn reviewed_list_keeps_reviewers_private_and_escapes_untrusted_content() {
        let cursor = ReviewedCursor {
            decided_us: 1_800_000_000_000_000,
            kind: "cover".into(),
            book_id: 31,
            decision_id: 91,
        };
        let page = ReviewedModerationPage {
            items: vec![ReviewedModerationDecision {
                cursor: cursor.clone(),
                book_title: "<script>alert(1)</script>".into(),
                outcome: "rejected".into(),
                reviewer_user_id: 17,
                reviewer_name: "<img src=x>".into(),
                reason: "<svg/onload=alert(1)>".into(),
            }],
            next_cursor: Some(cursor),
        };
        let html = render_reviewed(&page, Some("cover"), Some("rejected"));
        assert!(
            html.find("class=\"moderation-queues\"").unwrap()
                < html.find("class=\"admin-report-filters\"").unwrap()
        );
        assert!(html.contains("Обложка: Отклонено"));
        assert!(html.contains("<option value=\"cover\" selected>Обложки</option>"));
        assert!(html.contains("<option value=\"rejected\" selected>Отклонено</option>"));
        assert!(html.contains("<option value=\"all\">Все типы</option>"));
        assert!(html.contains("<option value=\"all\">Все решения</option>"));
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(html.contains("&lt;img src=x&gt;"));
        assert!(html.contains("&lt;svg/onload=alert(1)&gt;"));
        assert!(!html.contains("<script>alert(1)</script>"));
        assert!(html.contains("kind=cover&outcome=rejected&before=1800000000000000.cover.31.91"));
        assert_eq!(
            read_filter(Some("other"), &["approved", "rejected"]),
            Err(())
        );
    }

    #[test]
    fn empty_decision_reason_is_not_rendered() {
        assert!(reason_markup("").is_empty());
        assert!(reason_markup(" \t\n").is_empty());
        assert_eq!(
            reason_markup("<img src=x>"),
            "<p>Причина: &lt;img src=x&gt;</p>"
        );
    }

    #[test]
    fn internal_history_escapes_reviewer_name_and_reason() {
        let html = render_book_history(
            83,
            &[
                BookModerationHistoryEntry {
                    kind: "registration".into(),
                    outcome: "approved".into(),
                    reviewer_user_id: 17,
                    reviewer_name: "<script>moderator</script>".into(),
                    reason: "<img src=x>".into(),
                    decided_unix: 1_800_000_000,
                    decision_ref: "31".into(),
                },
                BookModerationHistoryEntry {
                    kind: "deletion".into(),
                    outcome: "rejected".into(),
                    reviewer_user_id: 18,
                    reviewer_name: "Other moderator".into(),
                    reason: "Недостаточно оснований".into(),
                    decided_unix: 1_800_000_001,
                    decision_ref: "2".into(),
                },
            ],
            false,
        );
        assert!(html.contains("Системная история книги #83"));
        assert!(html.contains("Регистрация: Одобрено"));
        assert!(html.contains("Удаление: Отклонено"));
        assert!(html.contains("&lt;script&gt;moderator&lt;/script&gt;"));
        assert!(html.contains("&lt;img src=x&gt;"));
        assert!(!html.contains("<script>moderator</script>"));
        assert!(!html.contains("<img src=x>"));
        assert!(html.contains("Регистрация"));
        assert!(html.contains("Обложки"));
    }

    #[test]
    fn restriction_history_shows_reason_and_moscow_time() {
        let html = render_book_history(
            9,
            &[BookModerationHistoryEntry {
                kind: "visibility".into(),
                outcome: "blocked".into(),
                reviewer_user_id: 17,
                reviewer_name: "Administrator".into(),
                reason: "<script>reason</script>".into(),
                decided_unix: 0,
                decision_ref: "1".into(),
            }],
            true,
        );
        assert!(html.contains("Видимость: Заблокирована"));
        assert!(html.contains("&lt;script&gt;reason&lt;/script&gt;"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("01.01.1970 03:00:00 МСК"));
    }
}
