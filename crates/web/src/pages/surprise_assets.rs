// Keep the existing default-OFF discovery feature available on the public
// reader without reintroducing the global navigation or changing CSP.
pub(super) fn with_surprise_assets(mut html: String) -> String {
    if crate::auth::surprise_http::enabled() {
        html = html
            .replace(
                "</head>",
                "<link rel=\"stylesheet\" href=\"/assets/surprise.css\">\n</head>",
            )
            .replace(
                "</body>",
                "<script src=\"/assets/surprise.js\" defer></script>\n</body>",
            );
    }
    html
}
