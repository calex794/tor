//! H-04: reviewed bulk configuration must not enable execution or use a stale template.
use super::{body, send, session_token_digest};
use axum::{http::StatusCode, Router};
use tor_books::repositories::postgres::{PaidOpeningCadence, PaidOpeningWrite, PgAuthoring};

pub(super) async fn run(
    app: &Router,
    repo: &PgAuthoring,
    owner: i64,
    session: &str,
    cookies: &str,
    csrf: &str,
    [book, raced]: [i64; 2],
) {
    let digest = session_token_digest(session.split_once('=').unwrap().1);
    let initial = repo.owned_paid_opening_form(&digest, book).await.unwrap();
    let other = repo.owned_paid_opening_form(&digest, raced).await.unwrap();
    assert_eq!(initial.selection, PaidOpeningWrite::Off);
    assert_eq!(other.selection, PaidOpeningWrite::Off);
    let response = send(app, "GET", "/me/books", cookies, "").await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = body(response).await;
    let snapshot = html
        .split("name=\"snapshot\" value=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let selection =
        format!("snapshot={snapshot}&mode=explicit&ids={book}%2C{raced}&csrf_token={csrf}");
    let route = "/me/books/bulk-opening";
    let choose = format!("action=choose&{selection}");
    let response = send(app, "POST", route, cookies, &choose).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = body(response).await;
    assert!(html.contains("name=\"opening_mode\""));
    assert!(html.contains("value=\"inherit\" disabled"));
    let preview = |mode: &str| {
        format!(
            "action=preview&{selection}&opening_mode={mode}&chapters_per_slot=2&interval_days=3&moscow_time=08%3A30&configured_cap=10"
        )
    };
    assert_eq!(
        send(app, "POST", route, cookies, &preview("inherit"))
            .await
            .status(),
        StatusCode::CONFLICT
    );
    let invalid = preview("override").replace("08%3A30", "28%3A30");
    assert_eq!(
        send(app, "POST", route, cookies, &invalid).await.status(),
        StatusCode::BAD_REQUEST
    );
    let review = preview("override");
    assert_eq!(
        send(app, "POST", route, session, &review).await.status(),
        StatusCode::FORBIDDEN
    );
    let response = send(app, "POST", route, cookies, &review).await;
    assert_eq!(response.status(), StatusCode::OK);
    let reviewed = body(response).await;
    assert!(reviewed.contains("Будет изменено: 2"));
    assert!(reviewed.contains("08:30"));
    assert_eq!(
        repo.owned_paid_opening_form(&digest, book).await.unwrap(),
        initial
    );
    fn apply_form(html: &str, csrf: &str) -> String {
        let key = html
            .split("name=\"plan\" value=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        format!("action=apply&plan={key}&csrf_token={csrf}")
    }
    let apply = apply_form(&reviewed, csrf);
    let response = send(app, "POST", route, cookies, &apply).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(body(response).await.contains("Успешно: 2."));
    let custom = PaidOpeningCadence {
        enabled: false,
        chapters_per_slot: 2,
        interval_days: 3,
        moscow_minute: 510,
        configured_cap: 10,
    };
    let saved = repo.owned_paid_opening_form(&digest, book).await.unwrap();
    assert_eq!(saved.selection, PaidOpeningWrite::Override(custom));
    assert_eq!(saved.revision, initial.revision + 1);
    assert_eq!(
        send(app, "POST", route, cookies, &apply).await.status(),
        StatusCode::CONFLICT
    );

    assert!(repo.author_paid_opening_form(owner).await.unwrap().is_none());
    let revision = repo
        .save_paid_opening_account_default(&digest, 0, custom)
        .await
        .unwrap();
    let response = send(app, "POST", route, cookies, &preview("inherit")).await;
    assert_eq!(response.status(), StatusCode::OK);
    let apply = apply_form(&body(response).await, csrf);
    let newer = PaidOpeningCadence {
        interval_days: 5,
        ..custom
    };
    repo.save_paid_opening_account_default(&digest, revision, newer)
        .await
        .unwrap();
    let response = send(app, "POST", route, cookies, &apply).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(body(response).await.contains("Успешно: 0. Пропущено: 2."));
    assert_eq!(
        repo.owned_paid_opening_form(&digest, book).await.unwrap(),
        saved
    );
    let response = send(app, "POST", route, cookies, &preview("inherit")).await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = send(
        app,
        "POST",
        route,
        cookies,
        &apply_form(&body(response).await, csrf),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(body(response).await.contains("Успешно: 2."));
    for id in [book, raced] {
        let view = repo.owned_paid_opening_form(&digest, id).await.unwrap();
        assert_eq!(view.selection, PaidOpeningWrite::Inherit);
        assert_eq!(view.inherited, Some(newer));
    }
    let response = send(app, "POST", route, cookies, &preview("inherit")).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = body(response).await;
    assert!(html.contains("Будет изменено: 0"));
    assert!(!html.contains("name=\"plan\""));
    let response = send(app, "POST", route, cookies, &preview("off")).await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = send(
        app,
        "POST",
        route,
        cookies,
        &apply_form(&body(response).await, csrf),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    for id in [book, raced] {
        let view = repo.owned_paid_opening_form(&digest, id).await.unwrap();
        assert_eq!(view.selection, PaidOpeningWrite::Off);
    }
}
