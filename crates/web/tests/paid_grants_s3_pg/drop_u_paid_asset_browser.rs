//! Real paid and live Layer pages with the negotiated raster source.
use super::*;
use std::process::Stdio;

pub(super) async fn verify(fixture: &Fixture<'_>, token: &str, purchase: Option<i64>) {
    let text_app =
        tor_web::with_paid_verified_source(fixture.base.clone(), fixture.text_source.clone());
    let corrupt: Arc<dyn VerifiedAssetSourcePort> = Arc::new(ImageWitness {
        source: fixture.source.clone(),
        effect: ImageEffect::Corrupt,
    });
    for (source, failure) in [(fixture.source.clone(), false), (corrupt, true)] {
        let app = tor_web::with_paid_verified_asset_source(text_app.clone(), source);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:3098")
            .await
            .expect("disposable paid raster listener");
        let server = tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .await
            .unwrap();
        });
        let input = json!({
            "chapter": fixture.pinned.chapter_id.wire(),
            "version": fixture.pinned.version_id.wire(),
            "asset": IMAGE,
            "token": token,
            "purchase": purchase.map(|id| id.to_string()),
            "failure": failure,
        });
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tools/drop_u_paid_asset_browser.cjs");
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
                let mut stdin = child.stdin.take().unwrap();
                serde_json::to_writer(&mut stdin, &input).unwrap();
            }
            child.wait_with_output()
        })
        .await;
        server.abort();
        let _ = server.await;
        let output = output.unwrap().unwrap();
        assert!(
            output.status.success(),
            "paid raster browser failed: layer={}, failure={failure}, exit={:?}",
            purchase.is_none(),
            output.status.code()
        );
        let marker = if failure {
            "DROP_U_PAID_RASTER_BROWSER_DENIED"
        } else {
            "DROP_U_PAID_RASTER_BROWSER_FULL"
        };
        assert!(
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .any(|line| line == marker)
        );
    }
}
