use super::*;
#[test]
fn cover_queue_escapes_titles_and_never_leaks_s3_keys() {
    let rows = vec![PendingCoverReview {
        id: 9,
        book_id: 2,
        title: "<script>bad</script>".into(),
        job_id: 38,
        submitted_by_user_id: 13,
        expected_slot_revision: 0,
        can_review: true,
    }];
    let html = queue_body(
        &rows,
        1,
        "csrf",
        2,
        3,
        CoverQueueFilters {
            administrator: false,
            infos: &ModerationCardInfos::new(),
            preview_available: true,
            search: None,
            kind: None,
            level: None,
            wait: None,
        },
    );
    assert!(html.contains("&lt;script&gt;bad&lt;/script&gt;"));
    assert!(!html.contains("<script>"));
    assert!(html.contains("/moderation/covers/9/preview"));
    assert!(html.contains("Первая обложка"));
    assert!(html.contains("moderation-review-confirm"));
    assert!(html.contains("name=\"confirmed\" value=\"yes\""));
    assert!(html.contains("formnovalidate>Одобрить обложку"));
    assert!(html.contains("rows=\"2\" required"));
    assert!(!html.contains("Продолжить одобрение"));
    assert!(html.contains("name=\"kind\""));
    assert!(html.contains("name=\"level\""));
    assert!(html.contains("name=\"wait\""));
    assert!(html.contains("Регистрация (2)"));
    assert!(html.contains("Удаление (3)"));
    assert!(!html.contains("staging/covers/"));
    let response = private_response(axum::response::Html(html), &[]);
    assert_eq!(
        response.headers()[axum::http::header::CONTENT_TYPE],
        "text/html; charset=utf-8",
        "moderator queue must render functional forms in Chromium"
    );
}

#[test]
fn administrator_cover_card_uses_candidate_preview_and_separate_decisions() {
    let rows = vec![PendingCoverReview {
        id: 9,
        book_id: 2,
        title: "<script>bad</script>".into(),
        job_id: 38,
        submitted_by_user_id: 13,
        expected_slot_revision: 4,
        can_review: true,
    }];
    let html = queue_body(
        &rows,
        1,
        "<&",
        2,
        3,
        CoverQueueFilters {
            administrator: true,
            infos: &ModerationCardInfos::new(),
            preview_available: true,
            search: None,
            kind: None,
            level: None,
            wait: None,
        },
    );
    assert!(html.contains("admin-queue-card__body"));
    assert!(html.contains("admin-queue-card__cover"));
    assert!(html.contains("Замена обложки"));
    assert!(html.contains("&lt;script&gt;bad&lt;/script&gt;"));
    assert!(!html.contains("<script>"));
    assert!(!html.contains("staging/covers/"));
    assert_eq!(
        html.matches(r#"action="/moderation/covers/9/decision""#)
            .count(),
        2
    );
    assert_eq!(html.matches(r#"value="&lt;&amp;""#).count(), 2);
    assert_eq!(
        html.matches(r#"name="expected_slot_revision" value="4""#)
            .count(),
        2
    );
}
