//! Capture real, already authorized SSR routes in disposable CI only.
use axum::Router;

#[path = "enot_visual_capture.rs"]
mod runner;

pub(super) async fn capture(app: &Router, cookie: &str, targets: &[(&str, &str)]) -> bool {
    if !runner::enabled() {
        return false;
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:3098")
        .await
        .expect("disposable visual fixture port");
    let router = app.clone();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .expect("disposable visual fixture server");
    });
    let captured = runner::capture_existing(cookie, targets).await;
    server.abort();
    let _ = server.await;
    captured
}
