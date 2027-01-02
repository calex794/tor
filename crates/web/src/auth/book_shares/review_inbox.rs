//! Unified administrative S049 workspace. Existing POST handlers own all decisions.
use super::{deny, status, ShareState};
use crate::pages::{self, admin_shell::queue_card};
use axum::{
    http::{HeaderMap, StatusCode},
    response::Response,
};
use serde::Deserialize;
use std::fmt::Write as _;
use tor_social::repositories::admin_review_inbox::{
    PgAdminReviewInbox, ReviewCursor, ReviewFilters, ReviewItem, ReviewPage, ReviewTab,
};

const PATH: &str = "/odmen/book-reports";
const KINDS: [(i16, &str, &str); 8] = [
    (1, "Жалоба на книгу", "book-reports"),
    (2, "Комментарий к книге", "book-reports"),
    (3, "Комментарий к бесплатной главе", "free-comment-reports"),
    (4, "Комментарий к платной главе", "paid-comment-reports"),
    (5, "Рекомендация пользователя", "recommendation-reports"),
    (6, "Апелляция: комментарий к книге", "book-comment-appeals"),
    (7, "Апелляция: бесплатная глава", "free-comment-appeals"),
    (8, "Апелляция: платная глава", "paid-comment-appeals"),
];

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReviewQuery {
    pub(super) history_before: Option<i64>,
    pub(super) tab: Option<String>,
    kind: Option<String>,
    q: Option<String>,
    sort: Option<String>,
    size: Option<u16>,
    after: Option<String>,
}

fn tab_code(tab: ReviewTab) -> &'static str {
    match tab {
        ReviewTab::Reports => "reports",
        ReviewTab::Appeals => "appeals",
        ReviewTab::History => "history",
    }
}

fn tab_path(tab: ReviewTab) -> &'static str {
    match tab {
        ReviewTab::Reports => "/odmen/book-reports?tab=reports",
        ReviewTab::Appeals => "/odmen/book-reports?tab=appeals",
        ReviewTab::History => "/odmen/book-reports?tab=history",
    }
}

/// Only a fixed, same-origin destination may be selected by the unified form.
pub(super) fn decision_destination(
    uri: &axum::http::Uri,
    legacy: &'static str,
    appeal: bool,
) -> &'static str {
    if uri.query() == Some("inbox=yes") {
        tab_path(if appeal {
            ReviewTab::Appeals
        } else {
            ReviewTab::Reports
        })
    } else {
        legacy
    }
}

fn parse_cursor(value: &str) -> Option<ReviewCursor> {
    if value.len() > 64 {
        return None;
    }
    let mut parts = value.split('.');
    let cursor = ReviewCursor {
        micros: parts.next()?.parse().ok()?,
        kind: parts.next()?.parse().ok()?,
        id: parts.next()?.parse().ok()?,
    };
    (parts.next().is_none() && cursor.micros > 0 && cursor.id > 0).then_some(cursor)
}

impl ReviewQuery {
    fn filters(&self) -> Result<ReviewFilters<'_>, StatusCode> {
        let tab = match self.tab.as_deref() {
            Some("reports") => ReviewTab::Reports,
            Some("appeals") => ReviewTab::Appeals,
            Some("history") => ReviewTab::History,
            _ => return Err(StatusCode::BAD_REQUEST),
        };
        if self.history_before.is_some() {
            return Err(StatusCode::BAD_REQUEST);
        }
        let kind = match self.kind.as_deref() {
            None | Some("") => None,
            Some(value) => Some(value.parse().map_err(|_| StatusCode::BAD_REQUEST)?),
        };
        let newest_first = match self.sort.as_deref() {
            None | Some("") => tab == ReviewTab::History,
            Some("newest") => true,
            Some("oldest") => false,
            _ => return Err(StatusCode::BAD_REQUEST),
        };
        let after = match self.after.as_deref() {
            None | Some("") => None,
            Some(value) => Some(parse_cursor(value).ok_or(StatusCode::BAD_REQUEST)?),
        };
        Ok(ReviewFilters {
            tab,
            kind,
            search: self.q.as_deref(),
            newest_first,
            after,
            limit: self.size.unwrap_or(20),
        })
    }

    pub(super) fn has_unified_fields(&self) -> bool {
        self.tab.is_some()
            || self.kind.is_some()
            || self.q.is_some()
            || self.sort.is_some()
            || self.size.is_some()
            || self.after.is_some()
    }
}

pub(super) async fn queue(
    s: &ShareState,
    headers: &HeaderMap,
    digest: &[u8; 32],
    query: ReviewQuery,
) -> Response {
    let filters = match query.filters() {
        Ok(filters) => filters,
        Err(code) => return deny(code),
    };
    let tab = filters.tab;
    let page = match PgAdminReviewInbox::new(s.accounts.pool().clone())
        .page(digest, filters)
        .await
    {
        Ok(page) => page,
        Err(error) => return deny(status(error)),
    };
    let (csrf, cookies) = s.cookies.csrf_for_page(headers);
    let body = render(&page, &query, tab, &csrf);
    let content = pages::admin_shell::render_review_workspace(
        tab_path(tab),
        &body,
        page.counts.reports,
        page.counts.appeals,
    );
    super::private_page(
        pages::layout("Жалобы и апелляции", "Администрирование", &content),
        &cookies,
    )
}

fn option(value: &str, label: &str, selected: bool) -> String {
    format!(
        r#"<option value="{value}"{}>{label}</option>"#,
        if selected { " selected" } else { "" },
    )
}

fn allowed_kind(tab: ReviewTab, kind: i16) -> bool {
    match tab {
        ReviewTab::Reports => kind <= 5,
        ReviewTab::Appeals => kind >= 6,
        ReviewTab::History => true,
    }
}

fn filter_form(query: &ReviewQuery, tab: ReviewTab) -> String {
    let selected_kind = query
        .kind
        .as_deref()
        .and_then(|value| value.parse::<i16>().ok());
    let mut kinds = option("", "Все объекты", selected_kind.is_none());
    for (kind, label, _) in KINDS {
        if allowed_kind(tab, kind) {
            kinds.push_str(&option(
                &kind.to_string(),
                label,
                selected_kind == Some(kind),
            ));
        }
    }
    let search = pages::escape_html(query.q.as_deref().unwrap_or(""));
    let newest = query
        .sort
        .as_deref()
        .filter(|value| !value.is_empty())
        .map_or(tab == ReviewTab::History, |value| value == "newest");
    let sort = format!(
        "{}{}",
        option("oldest", "Сначала старые", !newest),
        option("newest", "Сначала новые", newest)
    );
    let sizes = [20, 50, 100]
        .iter()
        .map(|size| {
            let label = size.to_string();
            option(&label, &label, *size == query.size.unwrap_or(20))
        })
        .collect::<String>();
    let tab = tab_code(tab);
    format!(
        r#"<form class="admin-review-filters admin-report-filters" method="get" action="{PATH}">
        <input type="hidden" name="tab" value="{tab}">
        <div class="admin-report-field"><label for="review-search">Поиск</label><input class="ui-input" id="review-search" name="q" value="{search}" placeholder="Книга, ник или ID" maxlength="120"></div>
        <div class="admin-report-field"><label for="review-kind">Объект</label><select class="ui-select" id="review-kind" name="kind">{kinds}</select></div>
        <div class="admin-report-field"><label for="review-sort">Порядок</label><select class="ui-select" id="review-sort" name="sort">{sort}</select></div>
        <div class="admin-report-field"><label for="review-size">На странице</label><select class="ui-select" id="review-size" name="size">{sizes}</select></div>
        <button class="ui-button" type="submit">Найти</button><a class="ui-button ui-button--ghost" href="{PATH}?tab={tab}">Сбросить</a></form>"#
    )
}

fn reason_label(reason: &str) -> String {
    match reason {
        "spam" => "Спам".to_owned(),
        "abuse" => "Оскорбления".to_owned(),
        "misleading" => "Вводит в заблуждение".to_owned(),
        "other" => "Другое".to_owned(),
        _ => pages::escape_html(reason),
    }
}

fn decision_label(decision: &str) -> &str {
    match decision {
        "reviewed" => "Жалоба обоснована",
        "dismissed" => "Жалоба отклонена",
        "denied" => "Комментарий оставлен скрытым",
        "restored" => "Комментарий восстановлен",
        _ => "Неизвестное решение",
    }
}

fn decision_form(route: &str, row: &ReviewItem, csrf: &str, action: &str, label: &str) -> String {
    let csrf = pages::escape_html(csrf);
    let id = row.case_id;
    format!(
        r#"<details class="admin-review-decision"><summary class="ui-button">{label}</summary>
        <form class="admin-form" method="post" action="/odmen/{route}/{id}/decision?inbox=yes">
        <input type="hidden" name="csrf_token" value="{csrf}">
        <label for="review-note-{}-{id}-{action}">Мотивировка решения</label>
        <textarea class="ui-textarea" id="review-note-{}-{id}-{action}" name="note" rows="2" maxlength="500" required></textarea>
        <button class="ui-button" type="submit" name="decision" value="{action}">Подтвердить</button></form></details>"#,
        row.kind, row.kind
    )
}

fn actions(row: &ReviewItem, actor: i64, route: &str, csrf: &str) -> String {
    if row.kind >= 6 {
        if row.reporter_id == actor
            || row.original_reviewer_id == Some(actor)
            || row.subject_id != Some(row.reporter_id)
        {
            return "<p>Апелляцию должен рассмотреть другой администратор.</p>".to_owned();
        }
        return format!(
            "{}{}",
            decision_form(route, row, csrf, "restored", "Восстановить комментарий"),
            decision_form(route, row, csrf, "denied", "Оставить скрытым")
        );
    }
    let mut html = decision_form(route, row, csrf, "reviewed", "Обоснована");
    html.push_str(&decision_form(route, row, csrf, "dismissed", "Отклонить"));
    if matches!(row.kind, 2..=4) && row.comment_id.is_some() {
        html.push_str(&decision_form(
            route,
            row,
            csrf,
            "hide_comment",
            "Скрыть комментарий",
        ));
    }
    html
}

fn card(row: &ReviewItem, actor: i64, csrf: &str, tab: ReviewTab) -> String {
    let Some((_, label, route)) = KINDS.iter().find(|(kind, _, _)| *kind == row.kind) else {
        return String::new();
    };
    let id = row.case_id;
    let book = row.book_id;
    let title = row.book_title.as_deref().map_or_else(
        || format!("Книга #{book}"),
        |title| {
            format!(
                r#"<a href="/books/{book}">{}</a>"#,
                pages::escape_html(title)
            )
        },
    );
    let reporter = queue_card::identity_link(
        Some(row.reporter_id),
        Some((row.reporter_exists, row.reporter_name.as_deref())),
    );
    let mut body = format!(
        r#"<h2>{label} · #{id}</h2><p>{title}</p><p>{} · МСК{}</p><p>{}: {reporter}</p>"#,
        pages::escape_html(&row.time_msk),
        if tab == ReviewTab::History {
            String::new()
        } else {
            format!(
                " · Ожидание: {}",
                queue_card::waiting_text(row.wait_seconds)
            )
        },
        if row.kind >= 6 {
            "Автор апелляции"
        } else {
            "Заявитель"
        }
    );
    if let Some(chapter) = row.chapter_id {
        let chapter_title = row
            .chapter_title
            .as_deref()
            .map(pages::escape_html)
            .unwrap_or_default();
        write!(
            body,
            "<p>Глава #{chapter} {chapter_title} · редакция #{}</p>",
            row.version_id.unwrap_or_default()
        )
        .expect("String");
    }
    if let Some(comment) = row.comment_id {
        write!(body, "<p>Комментарий #{comment}</p>").expect("String");
    }
    if row.subject_id.is_some() && row.kind < 6 {
        let subject = queue_card::identity_link(
            row.subject_id,
            Some((row.subject_exists, row.subject_name.as_deref())),
        );
        write!(
            body,
            "<p>{}: {subject}</p>",
            if row.kind == 5 {
                "Отправитель"
            } else {
                "Автор комментария"
            }
        )
        .expect("String");
    }
    write!(body, "<p>Причина: {}</p>", reason_label(&row.reason)).expect("String");
    if !row.details.is_empty() {
        write!(body, "<p>{}</p>", pages::escape_html(&row.details)).expect("String");
    }
    if let Some(content) = &row.content {
        write!(
            body,
            "<blockquote>{}</blockquote>",
            pages::escape_html(content)
        )
        .expect("String");
    }
    if row.kind >= 6 {
        let reviewer = queue_card::identity_link(
            row.original_reviewer_id,
            Some((
                row.original_reviewer_exists,
                row.original_reviewer_name.as_deref(),
            )),
        );
        if let (Some(report), Some(event)) = (row.original_report_id, row.hide_event_id) {
            let kind = row.kind - 4;
            write!(
                body,
                r#"<p><a href="{PATH}?tab=history&amp;kind={kind}&amp;q={report}#review-{kind}-{report}">Исходная жалоба #{report}</a> · решение о скрытии #{event}</p>"#
            ).expect("String");
        }
        write!(body, "<p>Первоначальный проверяющий: {reviewer}</p>").expect("String");
        if let Some(note) = &row.original_note {
            write!(body, "<p>Причина скрытия: {}</p>", pages::escape_html(note)).expect("String");
        }
    }
    let actions = if tab == ReviewTab::History {
        let reviewer = queue_card::identity_link(
            row.reviewer_id,
            Some((row.reviewer_exists, row.reviewer_name.as_deref())),
        );
        let label = decision_label(row.decision.as_deref().unwrap_or(""));
        let note = pages::escape_html(row.decision_note.as_deref().unwrap_or(""));
        let hidden = if row.kind < 6
            && row.action.as_deref().is_some_and(|action| {
                matches!(
                    action,
                    "hide_book_comment" | "hide_free_comment" | "hide_paid_comment"
                )
            }) {
            " · Комментарий скрыт"
        } else {
            ""
        };
        write!(
            body,
            "<p><strong>{label}{hidden}</strong> · {reviewer}</p><p>Мотивировка: {note}</p>"
        )
        .expect("String");
        String::new()
    } else {
        actions(row, actor, route, csrf)
    };
    format!(
        r#"<article class="admin-record admin-review-card" id="review-{}-{id}"><div class="admin-queue-card__body">{body}</div><div class="admin-review-card__actions">{actions}</div></article>"#,
        row.kind
    )
}

fn next_page(page: &ReviewPage, query: &ReviewQuery, tab: ReviewTab) -> String {
    let Some(cursor) = page.next else {
        return String::new();
    };
    let search = pages::escape_html(query.q.as_deref().unwrap_or(""));
    let kind = pages::escape_html(query.kind.as_deref().unwrap_or(""));
    let sort = pages::escape_html(query.sort.as_deref().unwrap_or(""));
    let tab = tab_code(tab);
    let size = query.size.unwrap_or(20);
    let cursor = format!("{}.{}.{}", cursor.micros, cursor.kind, cursor.id);
    format!(
        r#"<form method="get" action="{PATH}" class="admin-control-card__pagination"><input type="hidden" name="tab" value="{tab}"><input type="hidden" name="q" value="{search}"><input type="hidden" name="kind" value="{kind}"><input type="hidden" name="sort" value="{sort}"><input type="hidden" name="size" value="{size}"><input type="hidden" name="after" value="{cursor}"><button class="ui-button ui-button--ghost" type="submit">Следующая страница</button></form>"#
    )
}

fn render(page: &ReviewPage, query: &ReviewQuery, tab: ReviewTab, csrf: &str) -> String {
    let mut body = format!(
        r#"<section class="review-queue admin-review-workspace"><h1>Жалобы и апелляции</h1>{}"#,
        filter_form(query, tab)
    );
    if page.rows.is_empty() {
        body.push_str("<p>Записей не найдено.</p>");
    }
    for row in &page.rows {
        body.push_str(&card(row, page.actor, csrf, tab));
    }
    body.push_str(&next_page(page, query, tab));
    body.push_str("</section>");
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_parsing_and_tab_filters_are_bounded() {
        assert!(parse_cursor("100.2.9").is_some());
        for invalid in ["", "100.2.0", "100.2.9.extra", "-1.2.9", "x.2.9"] {
            assert!(parse_cursor(invalid).is_none());
        }
        let query = ReviewQuery {
            tab: Some("appeals".into()),
            ..Default::default()
        };
        assert_eq!(tab_code(query.filters().unwrap().tab), "appeals");
        let bad = ReviewQuery {
            tab: Some("bad".into()),
            ..Default::default()
        };
        assert!(bad.filters().is_err());
    }

    #[test]
    fn unified_return_never_accepts_an_external_url() {
        let uri: axum::http::Uri = "/odmen/book-reports/1/decision?inbox=yes".parse().unwrap();
        assert_eq!(
            decision_destination(&uri, "/odmen/book-reports", false),
            "/odmen/book-reports?tab=reports"
        );
        assert_eq!(
            decision_destination(&uri, "/odmen/book-comment-appeals", true),
            "/odmen/book-reports?tab=appeals"
        );
        let invalid: axum::http::Uri = "/odmen/book-reports/1/decision?inbox=https://evil.invalid"
            .parse()
            .unwrap();
        assert_eq!(
            decision_destination(&invalid, "/odmen/book-reports", false),
            "/odmen/book-reports"
        );
    }
}
