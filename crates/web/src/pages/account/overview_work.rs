//! Compact actionable work overview, backed by live domain projections.
use super::super::escape_html;
use std::fmt::Write as _;
use tor_books::repositories::postgres::book_delayed_schedule::WorkspaceOverviewQueue;
use tor_discussions::repositories::text_issues::OpenIssueSummary;

pub(crate) fn overview_work_metrics(
    queue: Option<&WorkspaceOverviewQueue>,
    issues: Option<&OpenIssueSummary>,
    income_days: u16,
    issues_before: Option<i64>,
) -> String {
    let mut links = String::new();
    if let Some(q) = queue {
        for (key, label, href, count) in [
            ("waiting", "Главы в очереди (расписание включено)", "/me/books?schedule=enabled&amp;refresh=1", q.waiting_enabled),
            ("reserve", "Запас менее 3 дней", "/me/books?reserve=lt3&amp;sort=reserve&amp;direction=asc&amp;refresh=1", q.low_reserve),
            ("moderation", "Книги на модерации", "/me/books?status=moderation&amp;refresh=1", q.moderation),
        ] {
            if count > 0 {
                write!(links, r#"<a class="me-work-filter" data-work-metric="{key}" data-work-count="{count}" href="{href}"><span>{label}</span><strong class="me-work-count">{count}</strong></a>"#).expect("String");
            }
        }
    }
    let open = issues.filter(|i| i.total > 0);
    if links.is_empty() && open.is_none() {
        return String::new();
    }
    let mut html = String::from(r#"<section class="me-home-panel me-home-work" aria-labelledby="me-work-overview-title"><h2 id="me-work-overview-title">Публикации и исправления</h2>"#);
    if !links.is_empty() {
        write!(html, r#"<div class="me-home-metrics">{links}</div>"#).expect("String");
    }
    if let Some(open) = open {
        write!(html, r#"<div class="me-work-issues" id="me-work-issues"><h3 data-work-metric="issues">Необработанные ошибки текста: {}</h3><ul>"#, open.total).expect("String");
        for book in &open.books {
            write!(html, r#"<li><a href="/me/books/{}/issues?status=open"><span>{}</span><strong class="me-work-count">{}</strong></a></li>"#, book.book_id, escape_html(&book.title), book.count).expect("String");
        }
        html.push_str("</ul>");
        if open.next_before.is_some() || issues_before.is_some() {
            write!(html, r#"<form method="get" action="/me#me-work-issues" aria-label="Страницы книг с ошибками"><input type="hidden" name="income_days" value="{income_days}">"#).expect("String");
            if issues_before.is_some() {
                html.push_str(r#"<button type="submit" class="ui-button ui-button--ghost ui-button--small">К началу</button>"#);
            }
            if let Some(next) = open.next_before {
                write!(html, r#"<button type="submit" name="issues_before" value="{next}" class="ui-button ui-button--ghost ui-button--small">Следующие книги</button>"#).expect("String");
            }
            html.push_str("</form>");
        }
        html.push_str("</div>");
    }
    html.push_str("</section>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;
    use tor_discussions::repositories::text_issues::OpenIssueBook;

    #[test]
    fn only_positive_facts_link_to_matching_live_filters() {
        assert!(overview_work_metrics(None, None, 30, None).is_empty());
        assert!(overview_work_metrics(Some(&WorkspaceOverviewQueue::default()), None, 30, None).is_empty());
        let queue = WorkspaceOverviewQueue { waiting_enabled: 7, low_reserve: 0, moderation: 2 };
        let issues = OpenIssueSummary {
            total: 9,
            books: vec![OpenIssueBook { book_id: 17, title: "<book>".into(), count: 4 }],
            next_before: Some(17),
        };
        let html = overview_work_metrics(Some(&queue), Some(&issues), 14, Some(99));
        assert!(html.contains("schedule=enabled&amp;refresh=1"));
        assert!(!html.contains("reserve=lt3"));
        assert!(html.contains("status=moderation&amp;refresh=1"));
        assert!(html.contains("Необработанные ошибки текста: 9"));
        assert!(html.contains("/me/books/17/issues?status=open"));
        assert!(html.contains("&lt;book&gt;"));
        assert!(!html.contains("<book>"));
        assert!(html.contains("name=\"income_days\" value=\"14\""));
        assert!(html.contains("name=\"issues_before\" value=\"17\""));
    }
}
