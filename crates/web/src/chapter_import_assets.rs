//! Same-origin chapter import scripts. The worker has no network capability.
use axum::{
    extract::Query,
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct AssetQuery {
    part: Option<String>,
}

pub async fn script(Query(query): Query<AssetQuery>) -> Response {
    let (source, worker) = match query.part.as_deref() {
        None | Some("page-v2") => (
            concat!(
                include_str!("../assets/chapter-import-journal.js"),
                "\n",
                include_str!("../assets/chapter-import-resume-store.js"),
                "\n",
                include_str!("../assets/newboo-chapter-import.js"),
                "\n",
                include_str!("../assets/chapter-import-resume-ui.js"),
                "\n",
                include_str!("../assets/chapter-import-upload.js"),
                "\n",
                include_str!("../assets/chapter-import-submit-ui.js"),
                "\n",
                include_str!("../assets/chapter-import-local-ui.js"),
            ),
            false,
        ),
        Some("worker-v1" | "worker-v2") => (
            concat!(
                include_str!("../assets/chapter-import-regex.js"),
                "\n",
                include_str!("../assets/chapter-import-local.js"),
                "\n",
                include_str!("../assets/chapter-import-toc.js"),
                "\n",
                include_str!("../assets/chapter-import-selection.js"),
                "\n",
                include_str!("../assets/chapter-import-fingerprint.js"),
                "\n",
                include_str!("../assets/chapter-import-journal.js"),
                "\n",
                include_str!("../assets/chapter-import-prepare.js"),
                "\n",
                include_str!("../assets/chapter-import-worker.js"),
            ),
            true,
        ),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let mut response = (
        [
            (
                header::CONTENT_TYPE,
                "application/javascript; charset=utf-8",
            ),
            (header::CACHE_CONTROL, "public, max-age=3600"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        source,
    )
        .into_response();
    if worker {
        response.headers_mut().insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("default-src 'none'; script-src 'self'; connect-src 'none'"),
        );
    }
    response
}
