//! Local monochrome account navigation icons, never remote assets.
const ICONS: &[(&str, &str)] = &[
    ("/me", r#"<path d="M3 11 12 3l9 8v9h-6v-6H9v6H3z"/>"#),
    ("/me/library", r#"<path d="M3 4h4v16H3zM10 4h4v16h-4zM17 5l4-1 3 15-4 1z"/>"#),
    ("/me/creators", r#"<circle cx="9" cy="7" r="3"/><path d="M3 20v-3a6 6 0 0 1 12 0v3M19 8v6m-3-3h6"/>"#),
    ("/collections", r#"<rect x="3" y="3" width="7" height="7" rx="1"/><rect x="14" y="3" width="7" height="7" rx="1"/><rect x="3" y="14" width="7" height="7" rx="1"/><rect x="14" y="14" width="7" height="7" rx="1"/>"#),
    ("/notifications", r#"<path d="M18 8a6 6 0 0 0-12 0c0 7-3 7-3 9h18c0-2-3-2-3-9M10 21h4"/>"#),
    ("/mail", r#"<rect x="3" y="5" width="18" height="14" rx="2"/><path d="m3 7 9 6 9-6"/>"#),
    ("/me/inbox", r#"<path d="M4 4h16v13H9l-5 4zM8 9h8m-8 4h5"/>"#),
    ("/me/books", r#"<rect x="4" y="3" width="16" height="18" rx="2"/><path d="M8 3v18m3-12h5m-5 4h5"/>"#),
    ("/me/layers", r#"<path d="m12 3 9 5-9 5-9-5zm-9 9 9 5 9-5M3 16l9 5 9-5"/>"#),
    ("/me/teams", r#"<circle cx="9" cy="7" r="3"/><circle cx="18" cy="9" r="2"/><path d="M2 20v-3a7 7 0 0 1 14 0v3m2-6a4 4 0 0 1 4 4v2"/>"#),
    ("/me/stats/continuations", r#"<path d="M3 3v18h18M7 17v-6m5 6V7m5 10V4"/>"#),
    ("/me/finance", r#"<rect x="3" y="5" width="18" height="14" rx="2"/><path d="M3 9h18m-5 5h2"/>"#),
    ("/personal-books", r#"<path d="M12 5C8 2 5 3 3 4v15c3-1 6-1 9 1 3-2 6-2 9-1V4c-2-1-5-2-9 1zm0 0v15"/>"#),
    ("/me/rankings", r#"<path d="M8 3h8v8a4 4 0 0 1-8 0zM8 5H4v3a4 4 0 0 0 4 4m8-7h4v3a4 4 0 0 1-4 4m-4 3v6m-4 0h8"/>"#),
    ("/me/referrals", r#"<rect x="3" y="8" width="18" height="4" rx="1"/><path d="M5 12v9h14v-9M12 8v13m0-13C3 8 6 0 10 5l2 3c9 0 6-8 2-3z"/>"#),
    ("/me/comment-appeals", r#"<path d="M12 3v18M6 21h12M3 7h18M6 7l-4 8h8zm12 0-4 8h8z"/>"#),
    ("/me/settings", r#"<circle cx="12" cy="12" r="3"/><path d="m9 3 6 0 1 4 4 1 1 5-4 2-2 5H9l-2-5-4-2 1-5 4-1z"/>"#),
    ("/me/notification-settings", r#"<path d="M15 8a5 5 0 0 0-10 0c0 6-2 6-2 8h14M8 20h4m6-11v10m-3-3h6"/>"#),
    ("/me/settings/password", r#"<rect x="4" y="10" width="16" height="11" rx="2"/><path d="M8 10V6a4 4 0 0 1 8 0v4m-4 4v3"/>"#),
    ("/me/security/sessions", r#"<rect x="3" y="3" width="15" height="12" rx="1"/><path d="M7 19h8m-4-4v4"/><rect x="16" y="10" width="5" height="11" rx="1"/>"#),
    ("/me/recommendations", r#"<path d="m12 3 2.5 6 6.5.5-5 4 1.5 6-5.5-3.5L6.5 19.5l1.5-6-5-4L9.5 9z"/>"#),
    ("/me/refunds/swap", r#"<path d="M3 8h18l-4-4m4 12H3l4 4"/>"#),
    ("/me/refunds", r#"<path d="M7 8h9a5 5 0 1 1 0 10H8M7 8l5-5M7 8l5 5"/>"#),
];

fn icon_svg(content: &str) -> String {
    format!(r#"<svg class="account-nav-icon" aria-hidden="true" focusable="false" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">{content}</svg>"#)
}

/// Only known server-rendered link openings are decorated. Run before the
/// active-route marker is applied so icons do not change navigation identity.
pub(super) fn decorate(navigation: &mut String) {
    for &(route, content) in ICONS {
        let start = format!(r#"<a class="dashboard-nav__item" href="{route}">"#);
        if navigation.contains(&start) {
            let decorated = format!("{start}{}", icon_svg(content));
            *navigation = navigation.replacen(&start, &decorated, 1);
        }
    }
}
