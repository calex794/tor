//! STATE-02: the existing private reader can complete the exact pending
//! edition without JavaScript, and a stale form cannot duplicate completion.
use super::{body, call, pg, Router, StatusCode};
use axum::http::header;

pub(super) async fn verify(
    app: &Router,
    url: &str,
    (reader, chapter, version): (i64, i64, i64),
    (cookie, csrf): (&str, &str),
) {
    let path = format!("/read/{chapter}");
    let complete = format!("{path}/complete");
    let response = call(app, "GET", &path, cookie, "").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(response.headers()["x-robots-tag"], "noindex, nofollow");
    let html = body(response).await;
    assert!(html.contains("Exact pending FREE text"));
    assert!(html.contains("Перейти к сохранённому месту"));
    assert!(html.contains(&format!("action=\"{complete}\"")));
    assert!(html.contains("name=\"expected_revision\" value=\"2\""));
    assert!(html.contains("name=\"char_offset\" value=\"23\""));
    assert!(!html.contains("/want-continuation"));
    let form = |offset, revision| {
        format!(
            "csrf_token={csrf}&version_id={version}&block_index=1&char_offset={offset}&expected_revision={revision}"
        )
    };
    let count = || {
        pg(
            url,
            &format!(
                "SELECT count(*) FROM reader_chapter_completions WHERE user_id={reader} AND chapter_id={chapter}"
            ),
        )
    };
    assert_eq!(count(), "0");
    assert_eq!(
        call(app, "POST", &complete, cookie, &form(5, 2))
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        call(app, "POST", &complete, cookie, &form(23, 1))
            .await
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(count(), "0");
    let response = call(app, "POST", &complete, cookie, &form(23, 2)).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        response.headers()[header::LOCATION],
        format!("{path}#continuation")
    );
    assert_eq!(count(), "1");
    assert_eq!(
        call(app, "POST", &complete, cookie, &form(23, 2))
            .await
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(count(), "1");
    let response = call(app, "GET", &path, cookie, "").await;
    assert_eq!(response.status(), StatusCode::OK);
    let completed = body(response).await;
    assert!(completed.contains("Глава уже отмечена прочитанной"));
    assert!(!completed.contains("/want-continuation"));
}
