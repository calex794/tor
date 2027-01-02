//! V10 sidebar: section navigation; saved-shelf filters stay in the results toolbar.
use std::fmt::Write;
use tor_reading::services::library::shelf::LibraryNavigationCounts;

fn link(html: &mut String, query: &str, label: &str, key: &str, current: bool) {
    link_with_current(html, query, label, key, if current { "page" } else { "" });
}

fn link_with_current(html: &mut String, query: &str, label: &str, key: &str, current: &str) {
    let current = match current {
        "page" => " aria-current=\"page\"",
        "location" => " aria-current=\"location\"",
        _ => "",
    };
    write!(
        html,
        "<a class=\"library-tab\" href=\"/me/library?{query}\"{current} aria-describedby=\"library-nav-count-{key}\">{label}<!--LIBRARY_NAV_COUNT:{key}--></a>"
    )
    .expect("write library nav");
}

fn group(html: &mut String, label: &str) {
    write!(
        html,
        "<div class=\"library-v10__nav-group\"><span class=\"library-v10__nav-label\">{label}</span>"
    )
    .expect("write library group");
}

pub(super) fn render(selected: &str) -> String {
    let mut html = String::new();
    group(&mut html, "Библиотека");
    link(&mut html, "view=all", "Все книги", "all", selected == "all");
    link(
        &mut html,
        "view=reading",
        "Продолжить чтение",
        "continue",
        selected == "reading",
    );
    let saved_current = if selected == "archive" {
        "location"
    } else if selected == "saved" {
        "page"
    } else {
        ""
    };
    link_with_current(
        &mut html,
        "view=saved",
        "Сохранённые книги",
        "saved",
        saved_current,
    );
    html.push_str("</div>");
    group(&mut html, "Отслеживание");
    link(
        &mut html,
        "view=updates",
        "Новые главы",
        "updates",
        selected == "updates",
    );
    let current = if selected == "shared" {
        " aria-current=\"page\""
    } else {
        ""
    };
    write!(
        html,
        "<a class=\"library-tab\" href=\"/library/shared\"{current}>Рекомендации друзей</a>"
    )
    .expect("write friends navigation");
    html.push_str("</div>");
    group(&mut html, "Аккаунт");
    link(
        &mut html,
        "view=history",
        "История чтения",
        "history",
        selected == "history",
    );
    link(
        &mut html,
        "view=purchased",
        "Приобретения",
        "purchased",
        selected == "purchased",
    );
    html.push_str("</div>");
    html
}

/// Accessible descriptions preserve the original link names and native
/// keyboard navigation. Unknown/unavailable counts remain empty, not zero.
pub(crate) fn attach_counts(mut html: String, counts: Option<&LibraryNavigationCounts>) -> String {
    let values = [
        ("all", counts.map(|c| c.all_books)),
        ("continue", counts.map(|c| c.continuable)),
        ("saved", counts.map(|c| c.saved)),
        ("updates", counts.map(|c| c.unread_updates)),
        ("history", counts.map(|c| c.history)),
        ("purchased", counts.map(|c| c.purchased)),
    ];
    for (key, value) in values {
        let span = match value {
            Some(value) => {
                let displayed = if key == "updates" && value >= 100 {
                    "99+".to_owned()
                } else {
                    value.to_string()
                };
                let title = if key == "updates" {
                    "Непрочитанные главы"
                } else if key == "history" {
                    "Подтверждённые завершения"
                } else {
                    "Всего"
                };
                format!(
                    r#"<span id="library-nav-count-{key}" class="library-v10__nav-count" data-library-count="{key}" aria-hidden="true" title="{title}">{displayed}</span>"#
                )
            }
            None => format!(r#"<span id="library-nav-count-{key}" hidden></span>"#),
        };
        html = html.replace(&format!("<!--LIBRARY_NAV_COUNT:{key}-->"), &span);
    }
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_totals_do_not_follow_the_page_cursor_or_invent_zero() {
        let counts = LibraryNavigationCounts {
            all_books: 40,
            continuable: 4,
            saved: 31,
            reading: 4,
            planned: 1,
            read: 8,
            paused: 1,
            dropped: 0,
            favorite: 3,
            unread_updates: 100,
            history: 78,
            purchased: 5,
        };
        let html = attach_counts(render("saved"), Some(&counts));
        assert_eq!(html.matches("data-library-count=").count(), 6);
        assert!(html
            .contains(r#"data-library-count="saved" aria-hidden="true" title="Всего">31</span>"#));
        assert!(html.contains(r#"data-library-count="updates" aria-hidden="true" title="Непрочитанные главы">99+</span>"#));
        assert!(!html.contains("<!--LIBRARY_NAV_COUNT:"));
        let unavailable = attach_counts(render("saved"), None);
        assert!(!unavailable.contains("data-library-count="));
        assert!(!unavailable.contains("<!--LIBRARY_NAV_COUNT:"));
    }

    #[test]
    fn friends_inbox_is_an_active_library_section() {
        let html = attach_counts(render("shared"), None);
        assert!(html.contains("href=\"/library/shared\" aria-current=\"page\""));
        assert_eq!(html.matches("aria-current=\"page\"").count(), 1);
        assert!(!html.contains("data-library-count="));
        assert!(!html.contains("<!--LIBRARY_NAV_COUNT:"));
    }

    #[test]
    fn archive_highlights_saved_parent_not_a_fake_page_link() {
        let html = attach_counts(render("archive"), None);
        assert!(html.contains("href=\"/me/library?view=saved\" aria-current=\"location\""));
        assert_eq!(html.matches("aria-current=").count(), 1);
    }

    #[test]
    fn sidebar_selects_exactly_one_existing_projection() {
        for selected in ["all", "reading", "saved", "updates", "history", "purchased"] {
            let html = render(selected);
            assert_eq!(html.matches("aria-current=\"page\"").count(), 1);
            assert!(html.contains(&format!("view={selected}\" aria-current=\"page\"")));
            assert!(html.contains("Приобретения"));
            assert!(html.contains("Сохранённые книги"));
            assert!(!html.contains("shelf_state="));
            assert!(!html.contains("shelf_favorite="));
            assert!(!html.contains("<!--LIBRARY_NAV_COUNT:favorite-->"));
            assert_eq!(html.matches("class=\"library-tab\"").count(), 7);
        }
    }
}
