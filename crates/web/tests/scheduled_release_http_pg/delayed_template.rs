use super::*;

pub(super) struct TemplateFixture<'a> {
    pub app: &'a Router,
    pub author: &'a PgAuthoring,
    pub url: &'a str,
    pub owner: i64,
    pub book: i64,
    pub cookie: &'a str,
    pub outsider_cookie: &'a str,
    pub csrf: &'a str,
}

pub(super) async fn assert_template_flow(
    fixture: TemplateFixture<'_>,
    manual: &tor_books::services::book_delayed_schedule::BookDelayedSchedule,
) {
    let TemplateFixture {
        app,
        author,
        url,
        owner,
        book,
        cookie,
        outsider_cookie,
        csrf,
    } = fixture;
    let path = "/me/settings/delayed-publication";
    let (status, page) = send(app, "GET", "/me/settings", "", cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("Шаблон отложенной публикации"));
    let first = format!(
        "expected_revision=0&interval_days=3&publication_times=06%3A05%2C18%3A10&csrf_token={csrf}"
    );
    assert_eq!(
        send(app, "POST", path, &first, cookie, "https://wrong.example")
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(app, "POST", path, &first, cookie, ORIGIN).await.0,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        author.get_book_delayed_schedule(owner, book).await.unwrap(),
        *manual
    );
    let cadence_page = format!("/me/books/{book}/settings/delayed-publication");
    let (status, page) = send(app, "GET", &cadence_page, "", cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains(r#"name="template_revision" value="1""#));
    let copy = format!("expected_revision=1&template_revision=1&csrf_token={csrf}");
    assert_eq!(
        send(app, "POST", &cadence_page, &copy, outsider_cookie, ORIGIN)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(app, "POST", &cadence_page, &copy, cookie, ORIGIN)
            .await
            .0,
        StatusCode::SEE_OTHER
    );
    let copied = author.get_book_delayed_schedule(owner, book).await.unwrap();
    assert_eq!(copied.interval_days, 3);
    assert_eq!(copied.publication_times, ["06:05", "18:10"]);
    assert!(!copied.enabled && copied.anchor_date.is_none() && copied.next_slot_utc.is_none());

    let (status, page) = send(app, "GET", "/me/books/new", "", cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains(r#"name="schedule_template_revision" value="1""#));
    let key = generate_session_token();
    let create = format!(
        "title=Cadence+template+{key}&target_language=ru&command_key={key}&schedule_template_revision=1&csrf_token={csrf}"
    );
    assert_eq!(
        send(app, "POST", "/me/books", &create, cookie, ORIGIN)
            .await
            .0,
        StatusCode::SEE_OTHER
    );
    let draft: i64 = pg(
        url,
        &format!("SELECT book_id FROM book_create_commands WHERE user_id={owner} AND command_key='{key}'"),
    )
    .parse()
    .unwrap();
    let draft_snapshot = author
        .get_book_delayed_schedule(owner, draft)
        .await
        .unwrap();
    assert_eq!(draft_snapshot.publication_times, ["06:05", "18:10"]);
    assert!(!draft_snapshot.enabled && draft_snapshot.next_slot_utc.is_none());

    let changed =
        format!("expected_revision=1&interval_days=1&publication_times=09%3A00&csrf_token={csrf}");
    assert_eq!(
        send(app, "POST", path, &changed, cookie, ORIGIN).await.0,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        send(app, "POST", path, &first, cookie, ORIGIN).await.0,
        StatusCode::CONFLICT
    );
    let stale_copy = format!("expected_revision=2&template_revision=1&csrf_token={csrf}");
    let (status, current) = send(app, "POST", &cadence_page, &stale_copy, cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(current.contains(r#"name="template_revision" value="2""#));
    assert_eq!(
        send(app, "POST", "/me/books", &create, cookie, ORIGIN)
            .await
            .0,
        StatusCode::SEE_OTHER,
        "an exact create replay must not re-read today's template"
    );
    let changed_create = create.replace(
        "schedule_template_revision=1",
        "schedule_template_revision=2",
    );
    assert_eq!(
        send(app, "POST", "/me/books", &changed_create, cookie, ORIGIN)
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        author
            .get_book_delayed_schedule(owner, draft)
            .await
            .unwrap(),
        draft_snapshot
    );
    assert_eq!(
        author.get_book_delayed_schedule(owner, book).await.unwrap(),
        copied
    );
    eprintln!("TOR_ENOT_S058_ACCOUNT_TEMPLATE_COPY_AND_REPLAY_OK");
}
