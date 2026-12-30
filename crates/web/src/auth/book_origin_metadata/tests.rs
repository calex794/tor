use super::*;

#[test]
fn s020_origin_form_escapes_book_title_and_has_no_publication_switch() {
    let book = ManagedOriginMetadata {
        title: "<script>alert(1)</script>".into(),
        original_language: "zh".into(),
        release_year: Some(2024),
        catalog_section: "novels/chinese".into(),
        author_name: "Автор \"<Script>\"".into(),
        genres: vec!["фэнтези".into(), "магия".into()],
        tags: vec!["перевод".into()],
        fandoms: vec!["наруто".into()],
        revision: 3,
    };
    let page = render(42, &book, "csrf").0;
    assert!(page.contains("&lt;script&gt;"));
    assert!(!page.contains("<script>alert(1)</script>"));
    assert!(page.contains("name=\"expected_revision\" value=\"3\""));
    assert!(page.contains("value=\"novels/chinese\" selected"));
    assert!(page.contains("name=\"author_name\""));
    assert!(page.contains("name=\"genres\""));
    assert!(page.contains("name=\"tags\""));
    assert!(page.contains("name=\"fandoms\""));
    assert!(page.contains("&quot;&lt;Script&gt;&quot;"));
    assert!(!page.contains("\"<Script>\""));
    assert!(!page.contains("name=\"visibility\""));
    assert!(!page.contains("name=\"access_level\""));
    assert!(!page.contains("name=\"target_language\""));
}

#[test]
fn s020_member_index_has_safe_links_and_escaped_title() {
    let html = render_index(
        42,
        "<script>unsafe</script>",
        "csrf",
        Properties {
            titles: "<form action=\"/me/books/42/settings/titles\"></form>".into(),
            description: "<form action=\"/me/books/42/description\"></form>".into(),
            origin: "<form action=\"/me/books/42/settings/origin\"></form>".into(),
            sources: "<form action=\"/me/books/42/settings/sources\"></form>".into(),
            ..Properties::default()
        },
    )
    .0;
    assert!(html.contains("Свойства книги"));
    assert!(!html.contains("/me/books/42/settings/ownership"));
    assert!(!html.contains("/me/books/42/settings/delete"));
    assert!(!html.contains("/me/books/42/settings/covers"));
    assert!(html.contains("&lt;script&gt;"));
    assert!(!html.contains("<script>"));
    for path in [
        "/me/books/42/settings/titles",
        "/me/books/42/description",
        "/me/books/42/settings/sources",
        "/me/books/42/settings/origin",
        "/me/books/42/settings/project-status",
        "/me/books/42/settings/related",
        "/me/books/42/settings/lifecycle",
    ] {
        assert!(html.contains(path));
    }
    assert!(!html.contains("name=\"guest_read_mode\""));
    assert!(!html.contains("/me/books/42/publish"));
    assert!(!html.contains("/me/books/42/chapters"));
    assert!(!html.contains("/me/books/42/settings/access-level"));
    let enabled = render_index(
        42,
        "Safe title",
        "csrf",
        Properties {
            owner: true,
            cover: crate::author_chapter_pages::cover_form(
                &tor_books::services::authoring::OwnedBook {
                    id: 42,
                    title: "Safe title".into(),
                },
                "csrf",
                None,
                false,
            ),
            age_editor: true,
            ..Properties::default()
        },
    )
    .0;
    assert!(enabled.contains("/me/books/42/settings/ownership"));
    assert!(!enabled.contains("class=\"bp-index\""));
    assert_eq!(enabled.matches("class=\"bp-tabs\"").count(), 1);
    assert_eq!(enabled.matches("data-bp-tab=").count(), 6);
    assert!(enabled.contains("data-bp-default=\"main\""));
    assert!(enabled.contains(r#"data-bp-tab="promo" href="/me/books/42/settings/related">Промо"#));
    let origin = enabled
        .split("id=\"bp-origin\"")
        .nth(1)
        .unwrap()
        .split("</section>")
        .next()
        .unwrap();
    assert!(!origin.contains("/settings/related"));
    assert_eq!(enabled.matches("data-cover-picker-input").count(), 1);
    assert!(enabled.contains(r#"action="/me/books/42/cover""#));
    assert!(enabled.contains(r#"for="cover-file""#));
    assert!(!html.contains("data-cover-picker-input"));
    assert!(enabled.find("id=\"bp-main\"").unwrap() < enabled.find("id=\"bp-cover\"").unwrap());
    assert!(enabled.find("id=\"bp-cover\"").unwrap() < enabled.find("id=\"bp-origin\"").unwrap());
    assert!(enabled.contains("/me/books/42/settings/delete"));
    assert!(enabled.contains("/me/books/42/settings/access-level"));
}

#[test]
fn s058_next_release_form_pins_one_edition_and_respects_paid_runtime() {
    let mut first = tor_books::repositories::postgres::book_delayed_schedule::QueueHead {
        chapter_id: 17,
        number: 9,
        title: "<queue>".into(),
        revision: 3,
        version_id: Some(44),
        paid: true,
        republishing: false,
    };
    let form = |head: &_, paid| delayed_publication::release_form(42, "a&b", head, paid);
    assert!(!form(&first, false).contains("<form"));
    let html = form(&first, true);
    assert!(html.contains("/me/books/42/chapters/17/release"));
    assert!(html.contains("&lt;queue&gt;"));
    assert!(html.contains(r#"name="csrf_token" value="a&amp;b""#));
    assert!(html.contains(r#"name="expected_revision" value="3""#));
    assert!(html.contains(r#"name="version_id" value="44""#));
    first.paid = false;
    assert!(form(&first, false).contains("Выпустить следующую главу"));
    first.version_id = None;
    assert!(!form(&first, true).contains("<form"));
}

#[test]
fn s058_publication_panel_preserves_schedule_and_shows_only_calculated_dates() {
    use tor_books::{
        repositories::postgres::book_delayed_schedule::QueuePreview,
        services::book_delayed_schedule::BookDelayedSchedule,
    };
    let mut preview = QueuePreview {
        schedule: BookDelayedSchedule {
            enabled: true,
            interval_days: 2,
            publication_times: vec!["09:00".into(), "09:00".into(), "18:00".into()],
            schedule_revision: 7,
            ..BookDelayedSchedule::default()
        },
        waiting: 12,
        legacy_schedules: 0,
        blocked: false,
        next_moscow: Some("01.01.2027 09:00".into()),
        last_moscow: Some("07.01.2027 18:00".into()),
        reserve_days: Some(7),
    };
    let fields = delayed_publication::schedule_fields(42, &preview.schedule, None, "a&b", true);
    assert!(fields.contains("09:00, 09:00, 18:00"));
    assert!(fields.contains(r#"name="return_to_properties" value="1""#));
    assert!(fields.contains(r#"name="expected_revision" value="7""#));
    assert!(fields.contains("a&amp;b"));
    let shift = delayed_publication::queue_shift_fields(42, &preview, "a&b");
    assert!(shift.contains("name=\"queue_chapter_no\""));
    assert!(shift.contains("type=\"datetime-local\""));
    assert!(shift.contains("name=\"queue_target_moscow\""));
    assert!(shift.contains("name=\"expected_revision\" value=\"7\""));
    assert!(shift.contains("a&amp;b"));
    let summary = delayed_publication::queue_summary(42, &preview);
    assert!(summary.contains("01.01.2027 09:00"));
    assert!(summary.contains("07.01.2027 18:00"));
    assert!(summary.contains("Запас: 7"));
    preview.schedule.enabled = false;
    assert!(delayed_publication::queue_shift_fields(42, &preview, "csrf").is_empty());
    let paused = delayed_publication::queue_summary(42, &preview);
    assert!(!paused.contains("01.01.2027"));
    assert!(!paused.contains("07.01.2027"));
    assert!(paused.contains("Автоматический выпуск выключен"));
    preview.schedule.enabled = true;
    preview.blocked = true;
    preview.legacy_schedules = 2;
    assert!(!delayed_publication::legacy_transition_fields(42, &preview, "csrf").contains("<form"));
    preview.schedule.enabled = false;
    let transition = delayed_publication::legacy_transition_fields(42, &preview, "a&b");
    assert!(transition.contains("Перевести в общую очередь"));
    assert!(transition.contains(r#"name="adopt_legacy_count" value="2""#));
    assert!(transition.contains(r#"name="adopt_legacy_confirm" value="1""#));
    assert!(transition.contains("a&amp;b"));
    preview.schedule.enabled = true;
    let blocked = delayed_publication::queue_summary(42, &preview);
    assert!(!blocked.contains("01.01.2027"));
    assert!(blocked.contains("Старые индивидуальные сроки: 2"));
    let page = render_index(
        42,
        "Book",
        "csrf",
        Properties {
            owner: true,
            schedule_panel: fields,
            ..Properties::default()
        },
    )
    .0;
    let publication = page.split("id=\"bp-release\"").nth(1).unwrap();
    assert!(publication.contains("name=\"publication_times\""));
    assert!(!publication.contains("Отложить несколько глав"));
}

#[test]
fn s058_delayed_visibility_form_is_explicit_and_versioned() {
    use tor_books::repositories::postgres::book_delayed_schedule::DelayedPreviewPolicy;
    let policy = DelayedPreviewPolicy {
        mode: "next".into(),
        count: 7,
        show_dates: true,
        revision: 3,
    };
    let form = delayed_publication::preview_fields(42, &policy, "<csrf>");
    assert!(form.contains(r#"value="next" selected"#));
    assert!(form.contains(r#"name="preview_count" min="1" max="10000" value="7""#));
    assert!(form.contains(r#"name="preview_dates" value="on" checked"#));
    assert!(form.contains(r#"name="expected_revision" value="3""#));
    assert!(form.contains("&lt;csrf&gt;"));
    assert!(!form.contains("name=\"enabled\""));
}
