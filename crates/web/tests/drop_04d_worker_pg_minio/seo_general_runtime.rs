//! Boot the actual binary with the general scope and independent SEO modes.
//! The parent test already installed the exact scope in disposable PG18.
use super::{Fixture, OwnerEditor, BUCKET, ORIGIN};
use reqwest::{header, Client, StatusCode};
use std::{
    env,
    net::TcpListener,
    process::{Child, Command, Stdio},
    time::Duration,
};

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn command(f: &Fixture, seo: &str, pack: bool, prefix: bool) -> (Command, String) {
    let local = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_tor-web"));
    command
        .env_clear()
        .env("DATABASE_URL", &f.url)
        .env("TOR_AUTH_ENABLED", "1")
        .env("TOR_PUBLIC_ORIGIN", ORIGIN)
        .env("TOR_LISTEN_ADDR", local.to_string())
        .env("TOR_FREE_S3_BUCKET", BUCKET)
        .env("TOR_FREE_S3_PUBLIC_ORIGIN", "http://127.0.0.1:9000")
        .env("TOR_FREE_PACK_READER_ENABLED", if pack { "1" } else { "0" })
        .env("TOR_SEO_MODE", seo)
        .env("TOR_CHAPTER_SEO_RENDER_GENERATION", "1")
        .env("AWS_ENDPOINT_URL_S3", "http://127.0.0.1:9000")
        .env("AWS_REGION", "us-east-1")
        .env("AWS_EC2_METADATA_DISABLED", "true")
        .env(
            "AWS_ACCESS_KEY_ID",
            env::var("TOR_TEST_S3_ACCESS_KEY").unwrap(),
        )
        .env(
            "AWS_SECRET_ACCESS_KEY",
            env::var("TOR_TEST_S3_SECRET_KEY").unwrap(),
        )
        .stdout(Stdio::null());
    if !prefix {
        command.env("TOR_GUEST_PREFIX_WORKER_ENABLED", "0");
    }
    (command, format!("http://{local}"))
}

async fn ready(server: &mut Server, client: &Client, origin: &str) {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            assert!(
                server.0.try_wait().unwrap().is_none(),
                "general runtime exited"
            );
            if client
                .get(format!("{origin}/readyz"))
                .send()
                .await
                .is_ok_and(|response| response.status() == StatusCode::OK)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("general runtime must be ready");
}

pub(super) async fn check(f: &Fixture, editor: &OwnerEditor, id: u64, tail: String) {
    assert_eq!(
        f.url,
        "postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_auth_read_ci"
    );
    assert_eq!(env::var("TOR_AUTH_READ_MATRIX_CI").as_deref(), Ok("1"));
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let settings = format!("/me/books/{}/settings", f.book);
    for (mode, revision) in [("disabled", 8), ("prepare-chapters", 10)] {
        let (mut child, origin) = command(f, mode, true, true);
        let mut server = Server(child.spawn().unwrap());
        ready(&mut server, &client, &origin).await;
        for path in [&settings[..], "/me/books/new"] {
            let response = client
                .get(format!("{origin}{path}"))
                .header(header::COOKIE, &editor.cookie)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert!(response
                .text()
                .await
                .unwrap()
                .contains("value=\"login_preview\">"));
        }

        for (requested, expected_revision) in [("login_preview", revision), ("open", revision + 1)]
        {
            let form = format!(
                "guest_read_mode={requested}&guest_open_through_chapter_no=10&guest_preview_percent=20&expected_revision={expected_revision}&csrf_token={}",
                editor.csrf
            );
            let response = client
                .post(format!("{origin}{}", editor.path))
                .header(header::ORIGIN, ORIGIN)
                .header(header::COOKIE, &editor.cookie)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(form)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::SEE_OTHER);
            if requested == "login_preview" {
                let response = client
                    .get(format!("{origin}/reader/{id}"))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(response.status(), StatusCode::OK);
                assert_eq!(response.headers()["x-robots-tag"], "noindex, nofollow");
                let html = response.text().await.unwrap();
                assert!(html.contains(&format!("/login?next=/reader/{id}")));
                assert!(!html.contains(&tail));
                let source = format!("{origin}/api/v1/chapters/{id}/free-source");
                let denied = client.get(&source).send().await.unwrap();
                assert_eq!(denied.status(), StatusCode::NOT_FOUND);
                let full = client
                    .get(source)
                    .header(header::COOKIE, &editor.cookie)
                    .send()
                    .await
                    .unwrap();
                assert_eq!(full.status(), StatusCode::OK);
                assert!(full.text().await.unwrap().contains(&tail));
            }
        }
        drop(server);
    }
    // Both genuine reader prerequisites still fail closed at startup.
    for (pack, prefix) in [(false, true), (true, false)] {
        let (mut child, _) = command(f, "disabled", pack, prefix);
        let mut server = Server(child.spawn().unwrap());
        let status = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                if let Some(status) = server.0.try_wait().unwrap() {
                    break status;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("incompatible general runtime must refuse startup");
        assert!(!status.success());
    }
    println!("AUTH_READ_GENERAL_INDEPENDENT_SEO_PASS: real binary, owner CAS, guest denial, authenticated full source, missing prerequisite refusal");
}
