use super::nav::{visible_route, GROUPS};
use super::*;

#[test]
fn authorized_report_outside_the_navigation_layer_has_a_member_header() {
    let report = audience_layout("Показы", "Отчёт", "<h1>Показы</h1>").0;
    assert!(report.contains("site-account-menu__trigger"));
    assert!(!report.contains(r#"href="/login""#));
    assert!(!report.contains("csrf_token"));
}

#[test]
fn release_version_shows_short_and_full_sha_or_explicit_unknown() {
    let sha = "0123456789abcdef0123456789abcdef01234567";
    let known = version_markup(Some(sha));
    assert!(known.contains(&format!(
        "Версия проекта: {}",
        crate::release_version::PACKAGE_VERSION
    )));
    assert!(known.contains(&format!("data-build-sha=\"{sha}\"")));
    assert!(known.contains(">01234567</code>"));
    let unknown = version_markup(None);
    assert!(unknown.contains("сборка не определена"));
    assert!(!unknown.contains("data-build-sha"));
    assert!(landing(AttentionCounts::default()).contains("data-testid=\"admin-release-version\""));
}

#[test]
fn build_time_shows_moscow_minute_or_explicit_unknown() {
    let now = time::macros::datetime!(2027-01-01 00:00 UTC);
    let known = build_time_markup(Some("2026-12-31T21:59:00Z"), now);
    assert!(known.contains(r#"data-build-age-seconds="7260">С момента сборки: 2 часа 1 минута"#));
    assert!(
        known.contains(r#"<time datetime="2026-12-31T21:59:00Z">01.01.2027 в 00:59 МСК</time>"#)
    );
    for value in [None, Some("<script>"), Some("2026-12-31T21:59:00+03:00")] {
        let unknown = build_time_markup(value, now);
        assert!(unknown.contains("Возраст сборки неизвестен"));
        assert!(!unknown.contains("data-build-age-seconds"));
        assert!(unknown.contains("Время сборки не определено"));
        assert!(!unknown.contains("<time"));
        assert!(!unknown.contains("<script>"));
    }
    assert!(landing(AttentionCounts::default()).contains("data-testid=\"admin-build-time\""));
}

#[test]
fn landing_distinguishes_known_zero_from_unavailable() {
    let known = landing(AttentionCounts {
        covers: Some(0),
        registrations: Some(4),
        deletions: Some(2),
    });
    assert!(known.contains(r#"data-attention-known="true">0</p>"#));
    let unknown = landing(AttentionCounts::default());
    assert!(unknown.contains(r#"data-attention-known="false">Нет данных</p>"#));
    assert!(known.contains(r#"data-attention-known="true">4</p>"#));
    assert!(known.contains(r#"data-attention-known="true">2</p>"#));
    assert_eq!(
        unknown.matches(r#"data-attention-known="false""#).count(),
        4
    );
    let nonzero = landing(AttentionCounts {
        covers: Some(17),
        ..AttentionCounts::default()
    });
    assert!(nonzero.contains(r#"data-attention-known="true">17</p>"#));
    assert!(unknown.contains("Требует внимания"));
    assert!(unknown.contains("/odmen/finance/refunds"));
    assert!(unknown.contains("/odmen/audience"));
    assert!(unknown.contains("/moderation/books/registrations"));
}

#[test]
fn moderation_navigation_uses_only_known_queue_counts() {
    let counts = AttentionCounts {
        registrations: Some(12),
        covers: Some(0),
        deletions: None,
    };
    let html = tabs("/moderation/covers", &counts);
    assert!(html.contains(r#"data-queue-count="12">12</span>"#));
    assert!(!html.contains(r#"data-queue-count="0">0</span>"#));
    assert_eq!(html.matches("data-queue-count=").count(), 1);
    assert_eq!(html.matches("aria-current=").count(), 1);
}

#[test]
fn traffic_page_has_a_unique_current_section() {
    let html = render("/odmen/security/traffic", "<h1>Fixture</h1>");
    assert_eq!(html.matches("aria-current=").count(), 2);
    assert!(html.contains(r#"href="/odmen/security/traffic" aria-current="location""#));
    assert!(landing(AttentionCounts::default()).contains(r#"href="/odmen/security/traffic""#));
}

#[test]
fn shared_navigation_has_eight_sections_and_all_existing_destinations_remain_reachable() {
    let overview = navigation("/odmen");
    assert_eq!(
        overview
            .matches("class=\"admin-shell__section-link\"")
            .count(),
        8
    );
    assert!(!overview.contains("<details "));
    assert_eq!(overview.matches("aria-current=").count(), 1);
    assert!(tabs("/odmen", &AttentionCounts::default()).is_empty());
    for group in GROUPS {
        let entry = format!(r#"href="{}""#, group.entry);
        assert_eq!(overview.matches(&entry).count(), 1);
        for (route, _) in group.links {
            if !visible_route(route) {
                continue;
            }
            let destination = format!(r#"href="{route}""#);
            let sidebar = navigation(route);
            assert_eq!(sidebar.matches("aria-current=").count(), 1);
            assert!(sidebar.contains(&format!(r#"{entry} aria-current="location""#)));
            let current = tabs(route, &AttentionCounts::default());
            assert_eq!(current.matches("aria-current=").count(), 1);
            assert!(current.contains(&format!(r#"{destination} aria-current="page""#)));
            for (other, _) in group.links {
                let link = format!(r#"href="{other}""#);
                assert_eq!(
                    current.matches(&link).count(),
                    if visible_route(other) { 1 } else { 0 }
                );
            }
        }
    }
}

#[test]
fn moderator_layout_does_not_expose_administrator_navigation() {
    let route = "/moderation/books/registrations";
    let moderator = moderation_layout(false, route, "Test", "Test", "<h1>Queue</h1>").0;
    assert!(!moderator.contains("admin-workspace-nav"));
    let admin = moderation_layout(true, route, "Test", "Test", "<h1>Queue</h1>").0;
    assert!(admin.contains(r#"href="/moderation/books/registrations" aria-current="location""#));
    assert!(admin.contains("admin-workspace-nav"));
}

#[test]
fn moderation_navigation_has_one_active_route_and_no_fake_counts() {
    for (route, _) in GROUPS[0].links {
        for history in [false, true] {
            let nav = moderation_navigation(route, &AttentionCounts::default(), history);
            assert_eq!(nav.matches("aria-current=").count(), 1);
            assert_eq!(nav.matches("class=\"moderation-queues\"").count(), 1);
            assert_eq!(nav.matches("class=\"mod-tools\"").count(), 1);
            assert!(!nav.contains("href=\"/odmen"));
            assert!(!nav.contains("(0)"));
            for (destination, _) in GROUPS[0].links {
                assert_eq!(nav.matches(&format!(r#"href="{destination}""#)).count(), 1);
            }
        }
    }
    let counts = AttentionCounts {
        registrations: Some(0),
        covers: Some(7),
        deletions: None,
    };
    let nav = moderation_navigation("/moderation/covers", &counts, false);
    assert!(nav.contains("Регистрация (0)"));
    assert!(nav.contains("Обложки (7)"));
    assert!(!nav.contains("Удаление ("));
    assert!(nav.contains(r#"href="/moderation/covers" aria-current="page""#));
}

#[test]
fn moderation_history_has_a_role_specific_shared_navigation() {
    let route = "/moderation/covers";
    let moderator = moderation_history_layout(false, route, "Test", "Test", "<h1>History</h1>").0;
    assert!(moderator.contains("class=\"moderation-queues\""));
    assert!(moderator.contains("href=\"/moderation/covers\" aria-current=\"location\""));
    assert!(!moderator.contains("admin-workspace-nav"));
    assert!(!moderator.contains("href=\"/odmen/book-reports\""));
    let admin = moderation_history_layout(true, route, "Test", "Test", "<h1>History</h1>").0;
    assert!(admin.contains("admin-workspace-nav"));
    assert!(admin.contains("href=\"/moderation/covers\" aria-current=\"page\""));
}

#[test]
fn current_section_is_unique_and_routes_are_preserved() {
    let html = render("/odmen/mail", "<h1>Fixture</h1>");
    assert_eq!(html.matches("aria-current=").count(), 2);
    assert!(html.contains(r#"href="/odmen/users" aria-current="location""#));
    assert!(html.contains(r#"href="/odmen/users" aria-current="page""#));
    assert!(html.contains(r#"href="/odmen""#));
    assert!(html.contains("<h1>Fixture</h1>"));
    assert!(html.contains(r#"aria-controls="admin-workspace-nav""#));
    assert!(html.contains(r#"class="workspace-nav-toggle__current">Пользователи"#));
    assert!(landing(AttentionCounts::default()).contains("workspace-nav-toggle__input"));
    assert!(!landing(AttentionCounts::default()).contains("Рабочие направления"));
    assert!(!html.contains(r#"<details class="admin-shell__nav-group""#));
    assert!(!html.contains(r#"href="/odmen/storage/s3""#));
    assert_eq!(
        tabs("/odmen/security/traffic", &AttentionCounts::default())
            .contains(r#"href="/odmen/storage/s3""#),
        cfg!(feature = "s3-free")
    );
    assert!(!html.contains("<script"));
    assert_eq!(
        landing(AttentionCounts::default())
            .matches("aria-current=")
            .count(),
        1
    );
}

#[test]
fn support_attention_is_shared_and_zero_or_unavailable_stays_hidden() {
    let html = render_support_workspace("/odmen/users", "", Some(3));
    assert_eq!(html.matches("data-support-count").count(), 2);
    assert_eq!(html.matches(">3</span>").count(), 2);
    assert!(!html.contains(r#"data-support-count aria-label="Обращения ожидают ответа" hidden"#));
    for count in [None, Some(0)] {
        let html = render_support_workspace("/odmen/support", "", count);
        assert_eq!(
            html.matches(r#"data-support-count aria-label="Обращения ожидают ответа" hidden"#)
                .count(),
            2
        );
    }
}
