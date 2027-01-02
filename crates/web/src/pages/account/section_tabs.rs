//! SSR section links shared by private account pages.
//! Navigation remains usable without JavaScript. Only compile-time local routes
//! are passed by callers; this does not authorize requests or change CSP.
use super::super::escape_html;
use std::fmt::Write;

/// The active key is a normalized, server-selected section, not request HTML.
/// Use aria-current=location when a child route belongs to the section.
#[derive(Clone, Copy)]
pub(crate) enum Current {
    Page,
    Location,
}

pub(crate) fn render(
    label: &str,
    links: &[(&str, &str, &str)],
    active: &str,
    current: Current,
) -> String {
    let mut html = format!(
        r#"<nav class="ui-tabs notifications-tabs" aria-label="{}">"#,
        escape_html(label)
    );
    let selected = links.iter().position(|(key, _, _)| *key == active);
    for (index, (_, title, href)) in links.iter().enumerate() {
        let (style, aria) = if Some(index) == selected {
            let aria = match current {
                Current::Page => r#" aria-current="page""#,
                Current::Location => r#" aria-current="location""#,
            };
            (" is-active", aria)
        } else {
            ("", "")
        };
        write!(
            html,
            r#"<a class="notifications-tab{style}" href="{}"{aria}>{}</a>"#,
            escape_html(href),
            escape_html(title)
        )
        .expect("section links");
    }
    html.push_str("</nav>");
    html
}

/// Direct and group mail retain their distinct authenticated routes.
pub(crate) fn mail(active_route: &str) -> String {
    let group = active_route.starts_with("/mail/group");
    let (active, current) = if group {
        (
            "groups",
            if active_route == "/mail/groups" {
                Current::Page
            } else {
                Current::Location
            },
        )
    } else {
        (
            "personal",
            if active_route == "/mail" {
                Current::Page
            } else {
                Current::Location
            },
        )
    };
    render(
        "Разделы почты",
        &[
            ("personal", "Личные сообщения", "/mail"),
            ("groups", "Группы", "/mail/groups"),
        ],
        active,
        current,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mail_links_have_one_current_section_on_index_and_child_routes() {
        for (route, href, current) in [
            ("/mail", "/mail", "page"),
            ("/mail/thread", "/mail", "location"),
            ("/mail/groups", "/mail/groups", "page"),
            ("/mail/groups/thread", "/mail/groups", "location"),
            ("/mail/groups/invite", "/mail/groups", "location"),
            ("/mail/group-invitations", "/mail/groups", "location"),
            ("/mail/group-transfers", "/mail/groups", "location"),
        ] {
            let html = mail(route);
            assert_eq!(html.matches("aria-current=").count(), 1);
            assert!(html.contains(&format!("href=\"{href}\" aria-current=\"{current}\"")));
            assert!(html.contains("href=\"/mail\""));
            assert!(html.contains("href=\"/mail/groups\""));
            assert!(!html.contains("<script"));
        }
    }

    #[test]
    fn section_labels_and_href_attributes_are_escaped_once() {
        let html = render(
            "<section>",
            &[("a", "<unsafe>", "/mail?q=a&b=\"test\"")],
            "a",
            Current::Page,
        );
        assert!(html.contains("aria-label=\"&lt;section&gt;\""));
        assert!(html.contains("&lt;unsafe&gt;"));
        assert!(html.contains("href=\"/mail?q=a&amp;b=&quot;test&quot;\""));
        assert!(!html.contains("<unsafe>"));
    }

    #[test]
    fn unknown_or_duplicate_keys_never_mark_multiple_links_current() {
        let links = [("a", "One", "/a"), ("a", "Two", "/b")];
        assert_eq!(
            render("Test", &links, "a", Current::Page)
                .matches("aria-current=")
                .count(),
            1
        );
        assert!(!render("Test", &links, "missing", Current::Page).contains("aria-current="));
    }
}
