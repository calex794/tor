use super::*;

fn facts() -> OwnerBookCardFacts {
    OwnerBookCardFacts {
        id: 1,
        original_title: String::new(),
        alternative_title: None,
        project_status: "ongoing".into(),
        catalog_section: String::new(),
        genres: vec![],
        tags: vec![],
        registered_date: String::new(),
        enabled: true,
        waiting: 8,
        blocked: false,
        reserve_days: Some(7),
        next_moscow: Some("02.01.2027 06:00".into()),
        last_moscow: Some("09.01.2027 06:00".into()),
    }
}

#[test]
fn queue_color_and_empty_completion_are_independent_of_translation_state() {
    let mut v = facts();
    for (days, tone) in [
        (7, "is-ok"),
        (6, "is-warn"),
        (3, "is-warn"),
        (2, "is-low"),
        (0, "is-low"),
    ] {
        v.reserve_days = Some(days);
        let html = queue_badge(1, Some(&v), true);
        assert!(html.contains(tone));
        assert!(html.contains(&format!("8 / {days} дн.")));
        assert!(html.contains("02.01.2027 06:00"));
    }
    v.enabled = false;
    let disabled = queue_badge(1, Some(&v), true);
    assert!(disabled.contains("is-neutral"));
    assert!(!disabled.contains("дн."));
    v.enabled = true;
    v.blocked = true;
    let blocked = queue_badge(1, Some(&v), true);
    assert!(blocked.contains("is-neutral"));
    assert!(!blocked.contains("дн."));
    v.blocked = false;
    v.waiting = 0;
    assert!(queue_badge(1, Some(&v), true).contains("is-low"));
    v.project_status = "completed".into();
    assert!(queue_badge(1, Some(&v), true).contains("is-neutral"));
    assert!(queue_badge(1, None, true).contains("Данные очереди недоступны"));
    assert!(translation_status("planned").is_empty());
}

#[test]
fn collaborator_card_does_not_render_owner_links_or_finance_without_entitlement() {
    let v = facts();
    let html = queue_badge(1, Some(&v), false);
    assert!(!html.contains("href="));
    assert!(html.contains("8 / 7 дн."));
    assert!(!admin_status(1, "moderation", false).contains("href="));
    assert!(!card_metrics::bottom_metrics(None, None, false).contains("owner-book-income"));
}
