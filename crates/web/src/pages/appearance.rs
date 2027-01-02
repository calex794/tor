use axum::{http::header, response::IntoResponse};

/// NEwBOO public design tokens, components and layout, kept separate from
/// the functioning reader/author styles until their port is independently tested.
pub async fn newboo_stylesheet() -> impl IntoResponse {
    static CSS: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        let mut css = String::from(include_str!("../../assets/newboo-port.css"));
        css.push('\n');
        css.push_str(include_str!("../../assets/newboo-home-carousel.css"));
        css.push('\n');
        css.push_str(include_str!("../../assets/newboo-book-detail.css"));
        css.push('\n');
        css.push_str(include_str!("../../assets/newboo-comments.css"));
        css.push('\n');
        css.push_str(include_str!("../../assets/newboo-support-widget.css"));
        css.push('\n');
        css.push_str(include_str!("../../assets/newboo-reader.css"));
        css.push('\n');
        css.push_str(include_str!("../../assets/newboo-archive-toc.css"));
        css.push('\n');
        css.push_str(include_str!("../../assets/newboo-layer-storefront.css"));
        css.push('\n');
        css.push_str(include_str!("../../assets/newboo-cover-picker.css"));
        css.push('\n');
        css.push_str(include_str!("../../assets/account-ui.css"));
        css.push('\n');
        css.push_str(include_str!("../../assets/author-layers.css"));
        css.push('\n');
        css.push_str(include_str!("../../assets/newboo-library.css"));
        css.push('\n');
        css.push_str(include_str!("../../assets/tor-appearance.css"));
        css.push('\n');
        css.push_str(include_str!("../../assets/tor-auth-dialog.css"));
        css.push('\n');
        css.push_str(include_str!("../../assets/admin-reports.css"));
        css.push('\n');
        css.push_str(include_str!("../../assets/tor-catalog-v5.css"));
        css.push('\n');
        css.push_str(include_str!("../../assets/author-properties.css"));
        css.push('\n');
        css.push_str(include_str!("../../assets/reader-surface.css"));
        css.push('\n');
        css.push_str(include_str!("../../assets/team-storefront.css"));
        css.push('\n');
        css.push_str(include_str!("../../assets/admin-seo.css"));
        css.push('\n');
        css.push_str(include_str!("../../assets/chapter-spellcheck.css"));
        css
    });
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        CSS.as_str(),
    )
}

/// Public preferences script runs before CSS to apply the saved appearance without flash.
pub async fn appearance_script(query: axum::extract::RawQuery) -> impl IntoResponse {
    use crate::author_chapter_http::editor_client::spellcheck_worker;
    if spellcheck_worker::matches_query(query.0.as_deref()) {
        return spellcheck_worker::response();
    }
    (
        [
            (
                header::CONTENT_TYPE,
                "application/javascript; charset=utf-8",
            ),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        // Only the exact versioned editor asset may run on private editor pages.
        if crate::author_chapter_http::editor_client::matches_query(query.0.as_deref()) {
            crate::author_chapter_http::editor_client::SCRIPT
        // The reader variant is presentation-only, including on guest previews.
        } else if query.0.as_deref().is_some_and(|q| {
            q == "reader=1"
                || q.strip_prefix("reader=1&v=")
                    .is_some_and(|v| v.len() == 40 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        }) {
            include_str!("../../assets/newboo-free-reader.js")
        } else if query
            .0
            .as_deref()
            .is_some_and(|q| q == "preferences=1" || q.starts_with("preferences=1&v="))
        {
            crate::header_nav::global_ui::preferences_source()
        } else {
            include_str!("../../assets/tor-appearance.js")
        },
    )
        .into_response()
}

/// UI-05 public-only home layout order. No account or analytics data is exposed.
pub async fn home_order_script() -> impl IntoResponse {
    (
        [
            (
                header::CONTENT_TYPE,
                "application/javascript; charset=utf-8",
            ),
            (header::CACHE_CONTROL, "public, max-age=3600"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        include_str!("../../assets/tor-home-order.js"),
    )
}
