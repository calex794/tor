//! Sitewide trend view on the existing administrator route and report permit.
use super::{administrator, secure, AudienceState};
use crate::pages::admin_shell::audience_layout;
use axum::{
    http::{HeaderMap, StatusCode},
    response::Response,
};
use std::{fmt::Write, time::Duration};
use tokio::time::{timeout_at, Instant};

pub(super) async fn page(
    state: &AudienceState,
    headers: &HeaderMap,
    days: i32,
    deadline: Instant,
) -> Response {
    let report = timeout_at(
        deadline - Duration::from_millis(100),
        state.store.publication_trends(days, None),
    )
    .await
    .ok()
    .and_then(Result::ok);
    match timeout_at(deadline, administrator(state, headers)).await {
        Ok(Ok(())) => {}
        Ok(Err(status)) => return secure(status),
        Err(_) => return secure(StatusCode::SERVICE_UNAVAILABLE),
    }
    let mut body = format!(
        "<section class=\"section\"><div class=\"container\"><h1>Публикации и продолжения</h1>{}<nav aria-label=\"Период\">",
        crate::flow_navigation::links(days)
    );
    for period in [1, 7, 30, 90] {
        let current = if period == days {
            " aria-current=\"page\""
        } else {
            ""
        };
        write!(
            body,
            r#"<a class="button button--quiet" href="?view=publication_trends&amp;days={period}"{current}>{period} дн.</a> "#
        )
        .expect("String");
    }
    body.push_str("</nav><p>Сводка сайта обновляется фоновыми пакетами; загрузка страницы не пересчитывает исходные записи.</p>");
    crate::auth::book_reading_stats::publication_section(&mut body, report.as_ref());
    body.push_str("</div></section>");
    secure(audience_layout(
        "Динамика публикаций",
        "Сохранённые факты",
        &body,
    ))
}
