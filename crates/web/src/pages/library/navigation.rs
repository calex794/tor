//! V10 sidebar: direct links to existing actor-local saved shelf filters.
use std::fmt::Write;
use tor_reading::services::library::shelf::{ShelfFilter, ShelfState};

fn link(html: &mut String, query: &str, label: &str, current: bool) {
    let current = if current {
        " aria-current=\"page\""
    } else {
        ""
    };
    write!(
        html,
        "<a class=\"library-tab\" href=\"/me/library?{query}\"{current}>{label}</a>"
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

pub(super) fn render(selected: &str, filter: Option<&ShelfFilter>) -> String {
    let filter = filter.filter(|_| selected == "saved");
    let state = filter.and_then(|filter| filter.state());
    let favorite = filter.is_some_and(|filter| filter.favorite_only());
    let mut html = String::new();
    group(&mut html, "Библиотека");
    link(&mut html, "view=all", "Все книги", selected == "all");
    link(
        &mut html,
        "view=reading",
        "Продолжить чтение",
        selected == "reading",
    );
    link(
        &mut html,
        "view=saved",
        "Сохранено",
        selected == "saved" && state.is_some() == favorite,
    );
    for choice in ShelfState::ALL {
        let query = format!("view=saved&amp;shelf_state={}", choice.as_str());
        link(
            &mut html,
            &query,
            choice.label(),
            state == Some(choice) && !favorite,
        );
    }
    html.push_str("</div>");
    group(&mut html, "Отслеживание");
    link(
        &mut html,
        "view=updates",
        "Новые главы",
        selected == "updates",
    );
    link(
        &mut html,
        "view=saved&amp;shelf_favorite=1",
        "Избранное",
        favorite && state.is_none(),
    );
    html.push_str("</div>");
    group(&mut html, "Аккаунт");
    link(
        &mut html,
        "view=history",
        "История чтения",
        selected == "history",
    );
    link(
        &mut html,
        "view=purchased",
        "Приобретения",
        selected == "purchased",
    );
    html.push_str("</div>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_selects_exactly_one_existing_projection() {
        for selected in ["all", "reading", "saved", "updates", "history", "purchased"] {
            let html = render(selected, None);
            assert_eq!(html.matches("aria-current=\"page\"").count(), 1);
            assert!(html.contains(&format!("view={selected}\" aria-current=\"page\"")));
            assert!(html.contains("Приобретения"));
            assert!(html.contains("view=saved&amp;shelf_favorite=1"));
            for state in ShelfState::ALL {
                assert!(html.contains(&format!("view=saved&amp;shelf_state={}", state.as_str())));
            }
        }
        let status = ShelfFilter::parse(None, Some("planned"), None).unwrap();
        let html = render("saved", Some(&status));
        assert_eq!(html.matches("aria-current=\"page\"").count(), 1);
        assert!(html.contains("shelf_state=planned\" aria-current=\"page\""));
        let favorite = ShelfFilter::parse(None, None, Some("1")).unwrap();
        let html = render("saved", Some(&favorite));
        assert_eq!(html.matches("aria-current=\"page\"").count(), 1);
        assert!(html.contains("shelf_favorite=1\" aria-current=\"page\""));
        let both = ShelfFilter::parse(None, Some("planned"), Some("1")).unwrap();
        let html = render("saved", Some(&both));
        assert_eq!(html.matches("aria-current=\"page\"").count(), 1);
        assert!(html.contains("view=saved\" aria-current=\"page\""));
    }
}
