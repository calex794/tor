//! Owner upload -> real PG queue -> G image worker -> public NEwBOO cover.
use super::*;
use async_trait::async_trait;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::Cursor,
    num::NonZeroU32,
    sync::{Arc, Mutex},
};
use tor_accounts::services::security::{
    generate_session_token, hash_password, session_token_digest,
};
use tor_books::repositories::{cover_review::PgCoverReview, cover_slots::PgCoverSlots};
use tor_ingest::{
    domain::cover::CoverError,
    repositories::cover_jobs::PgCoverJobs,
    services::{
        cover_jobs::CoverObjectStore,
        cover_worker::{CoverWorker, WorkerResult},
    },
};
use tor_web::cover_worker::PgBookCoverBridge;

fn assign_fixture_role(url: &str, sql: &str) {
    assert!(url.ends_with("/tor_ci") && url.contains("127.0.0.1"));
    let assigned = std::process::Command::new("psql")
        .args([
            "-X",
            "-A",
            "-t",
            "-q",
            "-v",
            "ON_ERROR_STOP=1",
            "--dbname",
            url,
            "--command",
            sql,
        ])
        .output()
        .unwrap();
    assert!(
        assigned.status.success(),
        "disposable moderator role fixture failed: {}",
        String::from_utf8_lossy(&assigned.stderr)
    );
}

#[derive(Clone, Default)]
pub(super) struct MemoryCoverStore {
    objects: Arc<Mutex<HashMap<String, Vec<u8>>>>,
}
fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}
#[async_trait]
impl CoverObjectStore for MemoryCoverStore {
    async fn get_bounded(&self, key: &str, max: usize) -> Result<Vec<u8>, CoverError> {
        let bytes = self
            .objects
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or(CoverError::Unavailable)?;
        if bytes.len() > max {
            return Err(CoverError::Invalid);
        }
        Ok(bytes)
    }
    async fn put_source_verified(
        &self,
        key: &str,
        bytes: &[u8],
        mime: &str,
        sha: &[u8; 32],
    ) -> Result<(), CoverError> {
        if !key.starts_with("staging/covers/sources/")
            || !matches!(mime, "image/png" | "image/jpeg" | "image/webp")
            || bytes.is_empty()
            || digest(bytes) != *sha
        {
            return Err(CoverError::Invalid);
        }
        self.objects
            .lock()
            .unwrap()
            .insert(key.to_owned(), bytes.to_vec());
        Ok(())
    }
    async fn put_verified(&self, key: &str, bytes: &[u8]) -> Result<(), CoverError> {
        if !key.starts_with("staging/covers/variants/") {
            return Err(CoverError::Invalid);
        }
        self.objects
            .lock()
            .unwrap()
            .insert(key.to_owned(), bytes.to_vec());
        Ok(())
    }
    async fn exists_verified(
        &self,
        key: &str,
        sha: &[u8; 32],
        size: i64,
    ) -> Result<bool, CoverError> {
        Ok(self
            .objects
            .lock()
            .unwrap()
            .get(key)
            .is_some_and(|bytes| i64::try_from(bytes.len()) == Ok(size) && digest(bytes) == *sha))
    }
}

fn png() -> Vec<u8> {
    let image = DynamicImage::ImageRgb8(RgbImage::from_pixel(80, 120, Rgb([30, 90, 160])));
    let mut result = Cursor::new(Vec::new());
    image.write_to(&mut result, ImageFormat::Png).unwrap();
    result.into_inner()
}

fn upload_request(
    uri: &str,
    csrf: &str,
    cookies: &str,
    origin: &str,
    mime: &str,
    bytes: &[u8],
) -> Request<Body> {
    const SEP: &str = "tor-cover-test-boundary";
    let mut body = format!(
        "--{SEP}\r\nContent-Disposition: form-data; name=\"csrf_token\"\r\n\r\n{csrf}\r\n\
         --{SEP}\r\nContent-Disposition: form-data; name=\"cover\"; filename=\"sample.png\"\r\n\
         Content-Type: {mime}\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{SEP}--\r\n").as_bytes());
    let mut request = Request::builder()
        .method("POST")
        .uri(uri)
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={SEP}"),
        )
        .header(header::COOKIE, cookies)
        .header(header::ORIGIN, origin)
        .body(Body::from(body))
        .unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 40001))));
    request
}

pub(super) async fn upload_and_show(
    app: &Router,
    store: &MemoryCoverStore,
    book_id: i64,
    cookies: &str,
    csrf: &str,
) {
    let path = format!("/me/books/{book_id}/cover");
    let source = png();
    assert_eq!(
        send(
            app,
            upload_request(&path, csrf, "", ORIGIN, "image/png", &source)
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(
            app,
            upload_request(
                &path,
                csrf,
                cookies,
                "https://evil.example",
                "image/png",
                &source
            )
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(
            app,
            upload_request(&path, "wrong", cookies, ORIGIN, "image/png", &source)
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    let rejected = send(
        app,
        upload_request(&path, csrf, cookies, ORIGIN, "image/png", b"<svg>bad</svg>"),
    )
    .await;
    assert_eq!(rejected.status(), StatusCode::SEE_OTHER);
    let error_url = format!("/me/books/{book_id}/settings?cover_error=invalid-image#bp-cover");
    assert_eq!(rejected.headers()[header::LOCATION], error_url);
    let error_page = send(
        app,
        request(
            "GET",
            error_url.split('#').next().unwrap(),
            "",
            cookies,
            ORIGIN,
        ),
    )
    .await;
    assert_eq!(error_page.status(), StatusCode::OK);
    assert!(body_of(error_page)
        .await
        .contains("Не удалось обработать обложку."));
    // The non-owner cannot alter a seeded book, even with their own valid session.
    let denied = "/me/books/901/cover";
    assert_eq!(
        send(
            app,
            upload_request(denied, csrf, cookies, ORIGIN, "image/png", &source)
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(
            app,
            request("GET", "/me/books/901/settings/covers", "", cookies, ORIGIN)
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    let stored_before_wrong_mime = store.objects.lock().unwrap().len();
    let wrong_mime = send(
        app,
        upload_request(&path, csrf, cookies, ORIGIN, "image/webp", &source),
    )
    .await;
    assert_eq!(wrong_mime.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        wrong_mime.headers()[header::LOCATION],
        format!("/me/books/{book_id}/settings?cover_error=mime-mismatch#bp-cover")
    );
    assert_eq!(
        store.objects.lock().unwrap().len(),
        stored_before_wrong_mime
    );
    // Ordinary metadata and an unspecified browser MIME must not prevent an
    // owner upload from reaching
    // the existing worker and independent moderation flow.
    let mut tagged = source[..source.len() - 12].to_vec();
    tagged.extend_from_slice(&[0, 0, 0, 0]);
    tagged.extend_from_slice(b"eXIf");
    tagged.extend_from_slice(&[0, 0, 0, 0]);
    tagged.extend_from_slice(&source[source.len() - 12..]);
    let posted = send(
        app,
        upload_request(
            &path,
            csrf,
            cookies,
            ORIGIN,
            "application/octet-stream",
            &tagged,
        ),
    )
    .await;
    assert_eq!(posted.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        posted.headers()[header::LOCATION],
        format!("/me/books/{book_id}/settings#bp-cover")
    );
    assert_eq!(posted.headers()[header::CACHE_CONTROL], "no-store");
    assert!(store.objects.lock().unwrap().iter().any(|(key, value)| {
        key.starts_with(&format!("staging/covers/sources/{book_id}/")) && value == &source
    }));
    let settings = send(
        app,
        request(
            "GET",
            &format!("/me/books/{book_id}/settings/covers"),
            "",
            cookies,
            ORIGIN,
        ),
    )
    .await;
    assert_eq!(settings.status(), StatusCode::OK);
    let csp = settings.headers()["content-security-policy"]
        .to_str()
        .unwrap();
    assert!(csp.contains("script-src 'self'"));
    assert!(csp.contains("img-src 'self' blob:"));
    assert!(csp.contains("frame-ancestors 'none'"));
    let settings_html = body_of(settings).await;
    assert!(settings_html.contains("book-cover-picker__frame"));
    assert!(settings_html.contains(">Обложка</h2>"));
    assert!(settings_html.contains(">Сохранить</button>"));
    assert!(!settings_html.contains("class=\"bp-index\""));
    assert_eq!(settings_html.matches("class=\"bp-tabs\"").count(), 1);
    assert_eq!(settings_html.matches("data-bp-tab=").count(), 6);
    assert!(settings_html.contains("data-bp-default=\"cover\""));
    for section in ["bp-main", "bp-cover", "bp-origin", "bp-access"] {
        assert!(settings_html.contains(&format!("id=\"{section}\"")));
    }
    assert!(
        settings_html.find("id=\"bp-main\"").unwrap()
            < settings_html.find("id=\"bp-cover\"").unwrap()
    );
    assert!(
        settings_html.find("id=\"bp-cover\"").unwrap()
            < settings_html.find("id=\"bp-origin\"").unwrap()
    );
    let unified = body_of(
        send(
            app,
            request(
                "GET",
                &format!("/me/books/{book_id}/settings"),
                "",
                cookies,
                ORIGIN,
            ),
        )
        .await,
    )
    .await;
    assert_eq!(unified.matches("data-cover-picker-input").count(), 1);
    assert!(unified.contains("data-bp-default=\"main\""));
    assert!(unified.contains("id=\"source-original\""));
    assert_eq!(settings_html.matches("data-cover-picker-input").count(), 1);
    let public_image = format!(r#"src="/covers/{book_id}/main.webp""#);
    let private_image = format!(r#"src="/me/books/{book_id}/cover/main.webp""#);
    assert!(!settings_html.contains(&public_image));
    assert!(settings_html.contains("name=\"cover\""));
    assert!(settings_html.contains("/assets/cover-picker.js"));
    assert!(!settings_html.contains("cover_file_2"));
    assert!(settings_html.contains("Обложка ожидает обработки."));
    let anonymous_settings = send(
        app,
        request(
            "GET",
            &format!("/me/books/{book_id}/settings/covers"),
            "",
            "",
            ORIGIN,
        ),
    )
    .await;
    assert_eq!(anonymous_settings.status(), StatusCode::SEE_OTHER);
    let page = send(
        app,
        request("GET", &format!("/books/{book_id}"), "", cookies, ORIGIN),
    )
    .await;
    assert_eq!(page.status(), StatusCode::OK);
    let workspace = body_of(page).await;
    let cover_link = format!(r#"href="/me/books/{book_id}/settings#bp-cover""#);
    assert_eq!(workspace.matches(cover_link.as_str()).count(), 1);
    let cover_action = format!(r#"class="owner-cover-action" {cover_link}"#);
    assert!(workspace.contains(&cover_action));
    assert!(workspace.contains("aria-label=\"Добавить обложку"));
    let index = body_of(send(app, request("GET", "/me/books", "", cookies, ORIGIN)).await).await;
    assert!(index.contains(&cover_action));
    assert!(!workspace.contains("Обложка ожидает обработки."));
    assert!(!workspace.contains(&private_image));

    // The production worker reads a durable PG lease and writes two real WebP
    // variants, then B atomically attaches the cover to the public book.
    let catalog = PgCatalog::connect(&std::env::var("TEST_DATABASE_URL").unwrap())
        .await
        .unwrap();
    let pool = catalog.pool();
    let jobs = PgCoverJobs::new(pool.clone());
    let slots = PgCoverSlots::new(pool.clone());
    let reviews = PgCoverReview::new(pool.clone());
    let bridge = PgBookCoverBridge::new(slots.clone());
    let worker = CoverWorker {
        jobs: &jobs,
        storage: store,
        books: &bridge,
    };
    // Real separate active site-moderator session. The owner and worker cannot
    // publish a processed image without an independent approved review.
    let accounts = tor_accounts::repositories::PgAccounts::from_pool(pool.clone());
    let reviewer_token = generate_session_token();
    let reviewer = accounts
        .register_with_session(
            &format!("cover-reviewer-{book_id}@tor-ci.example"),
            "Cover site moderator",
            &hash_password("CoverTestReviewer2026!").unwrap(),
            &session_token_digest(&reviewer_token),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let role_sql = format!(
        "INSERT INTO account_roles(user_id,role,is_active)
         VALUES({reviewer},'moderator',TRUE)"
    );
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.ends_with("/tor_ci") && url.contains("127.0.0.1"));
    assign_fixture_role(&url, &role_sql);
    let reviewer_digest = session_token_digest(&reviewer_token);
    let mut candidate = None;
    for _ in 0..16 {
        if let Some(review) = reviews
            .pending(&reviewer_digest, None)
            .await
            .unwrap()
            .into_iter()
            .find(|review| review.book_id == book_id)
        {
            candidate = Some(review);
            break;
        }
        let processed = worker.run_one().await.unwrap();
        match processed {
            WorkerResult::Idle => panic!("queued image was never processed"),
            WorkerResult::Attached | WorkerResult::Superseded | WorkerResult::RetryOrQuarantine => {
            }
        }
    }
    let candidate = candidate.expect("worker must submit a private candidate");
    assert_eq!(slots.current_slot(book_id).await.unwrap(), None);
    let private_path = format!("/me/books/{book_id}/cover/main.webp");
    let preview = send(app, request("GET", &private_path, "", cookies, ORIGIN)).await;
    assert_eq!(preview.status(), StatusCode::OK);
    assert_eq!(preview.headers()[header::CONTENT_TYPE], "image/webp");
    assert!(preview.headers()[header::CACHE_CONTROL]
        .to_str()
        .unwrap()
        .contains("no-store"));
    assert_eq!(
        send(app, request("GET", &private_path, "", "", ORIGIN))
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(
            app,
            request(
                "GET",
                &private_path,
                "",
                &format!("tor-dev-session={reviewer_token}"),
                ORIGIN,
            ),
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    let pending_owner =
        body_of(send(app, request("GET", "/me/books", "", cookies, ORIGIN)).await).await;
    assert!(pending_owner.contains(&format!("/me/books/{book_id}/cover/card.webp")));
    assert_eq!(
        send(
            app,
            request(
                "GET",
                &format!("/covers/{book_id}/main.webp"),
                "",
                "",
                ORIGIN,
            )
        )
        .await
        .status(),
        StatusCode::NOT_FOUND,
        "processed image must stay private until site approval"
    );
    // Only the owner row may provide a status: prove an arbitrary actor cannot see it.
    assert!(jobs
        .latest_for_author(book_id, 99999)
        .await
        .unwrap()
        .is_none());
    let owner = {
        let user = tor_accounts::repositories::PgAccounts::from_pool(catalog.pool());
        let record = user
            .find_user("tor_ci_account@example.com")
            .await
            .unwrap()
            .unwrap();
        record.id
    };
    assert_eq!(
        jobs.latest_for_author(book_id, owner)
            .await
            .unwrap()
            .as_deref(),
        Some("done")
    );
    let queue = send(
        app,
        request(
            "GET",
            "/moderation/covers",
            "",
            &format!("tor-dev-session={reviewer_token}"),
            ORIGIN,
        ),
    )
    .await;
    assert_eq!(queue.status(), StatusCode::OK);
    assert_eq!(
        queue.headers()[header::CONTENT_TYPE],
        "text/html; charset=utf-8"
    );
    let reviewer_csrf_cookie = cookie(&queue, "tor-dev-csrf=");
    let queue_body = body_of(queue).await;
    assert!(queue_body.contains(&format!("/moderation/covers/{}/decision", candidate.id)));
    let reviewer_csrf = csrf_token(&queue_body).to_owned();
    let reviewer_cookie = format!("tor-dev-session={reviewer_token}; {reviewer_csrf_cookie}");
    let decision_path = format!("/moderation/covers/{}/decision", candidate.id);
    let first = send(
        app,
        request(
            "POST",
            &decision_path,
            &format!("csrf_token={reviewer_csrf}&expected_slot_revision=0&action=approve"),
            &reviewer_cookie,
            ORIGIN,
        ),
    )
    .await;
    assert_eq!(first.status(), StatusCode::BAD_REQUEST);
    assert!(body_of(first).await.contains("Вернуться в очередь"));
    assert_eq!(
        slots.current_slot(book_id).await.unwrap(),
        None,
        "unfinished legacy review must not publish an unapproved image"
    );
    let decision = send(
        app,
        request(
            "POST",
            &decision_path,
            &format!(
                "csrf_token={reviewer_csrf}&expected_slot_revision=0&action=approve&confirmed=yes"
            ),
            &reviewer_cookie,
            ORIGIN,
        ),
    )
    .await;
    assert_eq!(decision.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        slots.current_slot(book_id).await.unwrap(),
        Some((candidate.job_id, 1)),
        "only the audited moderator decision may attach the public cover"
    );

    let pub_page = send(
        app,
        request("GET", &format!("/books/{book_id}"), "", "", ORIGIN),
    )
    .await;
    let html = body_of(pub_page).await;
    assert!(html.contains(&format!("src=\"/covers/{book_id}/main.webp\"")));
    let home = body_of(send(app, request("GET", "/", "", "", ORIGIN)).await).await;
    assert!(home.contains(&format!("src=\"/covers/{book_id}/card.webp\"")));
    let catalog_html =
        body_of(send(app, request("GET", "/catalog?q=Alice", "", "", ORIGIN)).await).await;
    assert!(catalog_html.contains(&format!("src=\"/covers/{book_id}/card.webp\"")));
    for variant in ["card.webp", "main.webp"] {
        let response = send(
            app,
            request(
                "GET",
                &format!("/covers/{book_id}/{variant}"),
                "",
                "",
                ORIGIN,
            ),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "image/webp");
    }
    let owned = body_of(
        send(
            app,
            request("GET", &format!("/books/{book_id}"), "", cookies, ORIGIN),
        )
        .await,
    )
    .await;
    assert!(owned.contains(&private_image));
    assert!(owned.contains(&cover_action));
    assert!(owned.contains("aria-label=\"Изменить обложку"));
    let index = body_of(send(app, request("GET", "/me/books", "", cookies, ORIGIN)).await).await;
    assert!(index.contains(&cover_action));
    assert!(index.contains(&format!("/me/books/{book_id}/cover/card.webp")));
    assert!(!owned.contains("Обложка одобрена модератором."));
    let settings = send(
        app,
        request(
            "GET",
            &format!("/me/books/{book_id}/settings/covers"),
            "",
            cookies,
            ORIGIN,
        ),
    )
    .await;
    assert_eq!(settings.status(), StatusCode::OK);
    let approved = body_of(settings).await;
    assert!(approved.contains("Обложка одобрена модератором."));
    assert!(approved.contains(&private_image));

    // MOD-COVER: a site moderator can remove an already approved cover,
    // without unpublishing its Book or deleting immutable private objects.
    let remove_path = format!("/moderation/books/{book_id}/cover-withdraw");
    let history_path = format!("/moderation/books/{book_id}/cover-history");
    let private_history = send(
        app,
        request("GET", &history_path, "", &reviewer_cookie, ORIGIN),
    )
    .await;
    assert_eq!(private_history.status(), StatusCode::OK);
    let history_body = body_of(private_history).await;
    assert!(history_body.contains("Снять действующую обложку"));
    assert!(history_body.contains("expected_slot_revision"));
    assert_eq!(
        send(
            app,
            request(
                "POST",
                &remove_path,
                &format!("csrf_token={csrf}&expected_slot_revision=1&reason=Policy"),
                cookies,
                ORIGIN
            )
        )
        .await
        .status(),
        StatusCode::FORBIDDEN,
        "Book owner is not a site moderator"
    );
    assert_eq!(
        send(
            app,
            request(
                "POST",
                &remove_path,
                &format!("csrf_token={reviewer_csrf}&expected_slot_revision=1&reason="),
                &reviewer_cookie,
                ORIGIN
            )
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    let confirmation = send(
        app,
        request(
            "POST",
            &remove_path,
            &format!("csrf_token={reviewer_csrf}&expected_slot_revision=1&reason=Policy"),
            &reviewer_cookie,
            ORIGIN,
        ),
    )
    .await;
    assert_eq!(confirmation.status(), StatusCode::BAD_REQUEST);
    assert!(body_of(confirmation).await.contains("Вернуться в очередь"));
    assert_eq!(
        slots.current_slot(book_id).await.unwrap(),
        Some((candidate.job_id, 1))
    );
    assign_fixture_role(
        &url,
        &format!("INSERT INTO account_roles(user_id,role,is_active) VALUES({owner},'moderator',true),({owner},'administrator',true) ON CONFLICT(user_id,role) DO UPDATE SET is_active=true"),
    );
    let confirmed = format!(
        "csrf_token={csrf}&expected_slot_revision=1&action=withdraw&reason=Policy&confirmed=yes"
    );
    assert_eq!(
        send(
            app,
            request("POST", &remove_path, &confirmed, cookies, ORIGIN)
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        slots.current_slot(book_id).await.unwrap(),
        Some((candidate.job_id, 2))
    );
    assert_eq!(
        reviews
            .current_active(&reviewer_digest, book_id)
            .await
            .unwrap(),
        None
    );
    for kind in ["card.webp", "main.webp"] {
        assert_eq!(
            send(
                app,
                request("GET", &format!("/covers/{book_id}/{kind}"), "", "", ORIGIN)
            )
            .await
            .status(),
            StatusCode::NOT_FOUND
        );
    }
    let public_after = send(
        app,
        request("GET", &format!("/books/{book_id}"), "", "", ORIGIN),
    )
    .await;
    assert_eq!(public_after.status(), StatusCode::OK);
    assert!(!body_of(public_after)
        .await
        .contains(&format!(r#"src="/covers/{book_id}/main.webp""#)));
    let owner_after = send(
        app,
        request("GET", &format!("/books/{book_id}"), "", cookies, ORIGIN),
    )
    .await;
    assert_eq!(owner_after.status(), StatusCode::OK);
    let workspace = body_of(owner_after).await;
    assert!(workspace.contains(&cover_link));
    assert!(!workspace.contains(&private_image));
    let history_after = body_of(
        send(
            app,
            request("GET", &history_path, "", &reviewer_cookie, ORIGIN),
        )
        .await,
    )
    .await;
    assert!(history_after.contains("withdrawn"));
    assert!(history_after.contains("Действующая обложка отсутствует"));
    assert_eq!(
        send(
            app,
            request("POST", &remove_path, &confirmed, cookies, ORIGIN)
        )
        .await
        .status(),
        StatusCode::CONFLICT,
        "stale/duplicate moderator withdrawal cannot revoke a later cover"
    );
    let all_reviews = reviews
        .private_history(&reviewer_digest, book_id)
        .await
        .unwrap();
    assert_eq!(all_reviews.len(), 2);
    assert!(all_reviews.iter().any(|item| item.outcome == "approved"));
    assert!(all_reviews
        .iter()
        .any(|item| { item.outcome == "withdrawn" && item.reviewer_user_id == owner }));
    assign_fixture_role(
        &url,
        &format!("UPDATE account_roles SET is_active=false WHERE user_id={owner} AND role='administrator'"),
    );
    // A fresh reviewed replacement must recover from withdrawal. Without
    // resetting is_withdrawn on approval, the slot advances but remains hidden.
    let replacement = DynamicImage::ImageRgb8(RgbImage::from_pixel(80, 120, Rgb([90, 30, 160])));
    let mut encoded = Cursor::new(Vec::new());
    replacement
        .write_to(&mut encoded, ImageFormat::Png)
        .unwrap();
    let uploaded = send(
        app,
        upload_request(
            &path,
            csrf,
            cookies,
            ORIGIN,
            "image/png",
            &encoded.into_inner(),
        ),
    )
    .await;
    assert_eq!(uploaded.status(), StatusCode::SEE_OTHER);
    let mut replacement_review = None;
    for _ in 0..16 {
        if let Some(review) = reviews
            .pending(&reviewer_digest, None)
            .await
            .unwrap()
            .into_iter()
            .find(|review| review.book_id == book_id && review.expected_slot_revision == 2)
        {
            replacement_review = Some(review);
            break;
        }
        let processed = worker.run_one().await.unwrap();
        match processed {
            WorkerResult::Idle => panic!("new cover candidate must reach site moderation"),
            WorkerResult::Attached | WorkerResult::Superseded | WorkerResult::RetryOrQuarantine => {
            }
        }
    }
    let replacement_review = replacement_review.expect("replacement cover pending review");
    let own_cover_path = format!("/moderation/covers/{}/decision", replacement_review.id);
    let queue_path = format!("/moderation/covers?q={book_id}");
    let moderator_queue =
        body_of(send(app, request("GET", &queue_path, "", cookies, ORIGIN)).await).await;
    assert!(!moderator_queue.contains(&own_cover_path));
    assert!(moderator_queue.contains("Её должен рассмотреть другой модератор"));
    let decision_body =
        format!("csrf_token={csrf}&expected_slot_revision=2&action=approve&confirmed=yes");
    assert_eq!(
        send(
            app,
            request("POST", &own_cover_path, &decision_body, cookies, ORIGIN)
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        slots.current_slot(book_id).await.unwrap(),
        Some((candidate.job_id, 2))
    );
    assign_fixture_role(
        &url,
        &format!("UPDATE account_roles SET is_active=true WHERE user_id={owner} AND role='administrator'"),
    );
    let admin_queue =
        body_of(send(app, request("GET", &queue_path, "", cookies, ORIGIN)).await).await;
    assert!(admin_queue.contains(&own_cover_path));
    assert_eq!(
        send(
            app,
            request("POST", &own_cover_path, &decision_body, cookies, ORIGIN)
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    let history = reviews
        .private_history(&reviewer_digest, book_id)
        .await
        .unwrap();
    assert!(history.iter().any(|item| {
        item.outcome == "approved"
            && item.job_id == replacement_review.job_id
            && item.reviewer_user_id == owner
    }));
    assign_fixture_role(
        &url,
        &format!("UPDATE account_roles SET is_active=false WHERE user_id={owner} AND role IN ('administrator','moderator')"),
    );
    assert_eq!(
        slots.current_slot(book_id).await.unwrap(),
        Some((replacement_review.job_id, 3))
    );
    assert_eq!(
        reviews
            .current_active(&reviewer_digest, book_id)
            .await
            .unwrap(),
        Some(3)
    );
    assert_eq!(
        send(
            app,
            request(
                "GET",
                &format!("/covers/{book_id}/main.webp"),
                "",
                "",
                ORIGIN
            )
        )
        .await
        .status(),
        StatusCode::OK,
        "new approval must restore same-origin public coverage"
    );
}
