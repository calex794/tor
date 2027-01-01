//! Real paid and live Layer selected-source browser, plus failing provider.
use super::*;
use std::process::Stdio;

pub(super) async fn verify(
    app: &Router,
    failing: Option<&Router>,
    pinned: ChapterVersionRef,
    (purchase, buyer): (i64, &str),
    layer: Option<&str>,
) {
    verify_inner(app, failing, pinned, (purchase, buyer), layer, false).await;
}

#[cfg(feature = "s3-free")]
pub(super) async fn verify_direct(
    app: &Router,
    pinned: ChapterVersionRef,
    buyer: (i64, &str),
) {
    verify_inner(app, None, pinned, buyer, None, true).await;
}

async fn verify_inner(
    app: &Router,
    failing: Option<&Router>,
    pinned: ChapterVersionRef,
    (purchase, buyer): (i64, &str),
    layer: Option<&str>,
    direct: bool,
) {
    for (app, failure) in std::iter::once((app, false)).chain(failing.map(|app| (app, true))) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:3098")
            .await
            .expect("disposable paid selected-source listener");
        let app = app.clone();
        let server = tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .await
            .unwrap();
        });
        let fixture = json!({
            "chapter": pinned.chapter_id.wire(),
            "version": pinned.version_id.wire(),
            "purchase": purchase.to_string(),
            "buyer": buyer,
            "layer": layer,
            "failure": failure,
            "direct": direct,
        });
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tools/drop_u_paid_source_browser.cjs");
        let output = tokio::task::spawn_blocking(move || {
            let mut child = Command::new("timeout")
                .args(["-k", "5s", "90s", "node"])
                .arg(script)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            {
                let mut input = child.stdin.take().unwrap();
                serde_json::to_writer(&mut input, &fixture).unwrap();
            }
            child.wait_with_output()
        })
        .await;
        server.abort();
        let _ = server.await;
        let output = output.unwrap().unwrap();
        assert!(
            output.status.success(),
            "selected paid browser failed: failure={failure}, exit={:?}",
            output.status.code()
        );
        let marker = if failure {
            "DROP_U_PAID_SOURCE_BROWSER_DENIED"
        } else {
            "DROP_U_PAID_SOURCE_BROWSER_FULL"
        };
        assert!(String::from_utf8_lossy(&output.stdout)
            .lines()
            .any(|line| line == marker));
    }
    if layer.is_some() {
        println!("DROP_U_PAID_SELECTED_SOURCE_CHROMIUM_OK");
    }
    if direct {
        println!("DIRECT_PAID_SINGLE_CHROMIUM_OK");
    }
}
