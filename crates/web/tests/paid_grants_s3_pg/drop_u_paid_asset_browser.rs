//! Real paid and live Layer pages with the negotiated raster source.
use super::*;
use std::process::Stdio;

struct BrowserCase<'a> {
    pinned: ChapterVersionRef,
    purchase: Option<i64>,
    failure: bool,
    assets: Option<&'a [String]>,
    toc: Option<&'a [Value]>,
}

pub(super) async fn verify(fixture: &Fixture<'_>, token: &str, purchase: Option<i64>) {
    let corrupt: Arc<dyn VerifiedAssetSourcePort> = Arc::new(ImageWitness {
        source: fixture.source.clone(),
        effect: ImageEffect::Corrupt,
    });
    for (source, failure) in [(fixture.source.clone(), false), (corrupt, true)] {
        run_case(
            fixture,
            token,
            source,
            BrowserCase {
                pinned: fixture.pinned,
                purchase,
                failure,
                assets: None,
                toc: None,
            },
        )
        .await;
    }
}

pub(super) async fn verify_scale(
    fixture: &Fixture<'_>,
    pinned: ChapterVersionRef,
    token: &str,
    purchase: i64,
    assets: &[String],
    toc: &[Value],
) {
    run_case(
        fixture,
        token,
        fixture.source.clone(),
        BrowserCase {
            pinned,
            purchase: Some(purchase),
            failure: false,
            assets: Some(assets),
            toc: Some(toc),
        },
    )
    .await;
}

async fn run_case(
    fixture: &Fixture<'_>,
    token: &str,
    source: Arc<dyn VerifiedAssetSourcePort>,
    case: BrowserCase<'_>,
) {
    let text_app =
        tor_web::with_paid_verified_source(fixture.base.clone(), fixture.text_source.clone());
    let app = tor_web::with_paid_verified_asset_source(text_app, source);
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
        "chapter": case.pinned.chapter_id.wire(),
        "version": case.pinned.version_id.wire(),
        "asset": IMAGE,
        "token": token,
        "purchase": case.purchase.map(|id| id.to_string()),
        "failure": case.failure,
        "scale_assets": case.assets,
        "scale_toc": case.toc,
    });
    let scale = case.assets.is_some();
    let timeout = if scale { "180s" } else { "90s" };
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/drop_u_paid_asset_browser.cjs");
    let output = tokio::task::spawn_blocking(move || {
        let mut child = Command::new("timeout")
            .args(["-k", "5s", timeout, "node"])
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
        "paid raster browser failed: layer={}, failure={}, scale={scale}, exit={:?}",
        case.purchase.is_none(),
        case.failure,
        output.status.code()
    );
    let marker = if scale {
        "CLIENT_PERF_REAL_PAID_MEDIA_OK"
    } else if case.failure {
        "DROP_U_PAID_RASTER_BROWSER_DENIED"
    } else {
        "DROP_U_PAID_RASTER_BROWSER_FULL"
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.lines().any(|line| line == marker));
    if scale {
        for marker in [
            "TOR_CLIENT_PERF_REAL_PAID_MEDIA ",
            "TOR_CLIENT_PERF_REAL_PAID_TOC ",
        ] {
            let results: Vec<_> = stdout
                .lines()
                .filter(|line| line.starts_with(marker))
                .collect();
            assert_eq!(results.len(), 2);
            for line in results {
                println!("{line}");
            }
        }
    }
}
