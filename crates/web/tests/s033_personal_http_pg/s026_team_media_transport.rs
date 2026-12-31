//! S026: real multipart + repository + object transport through Axum.
use super::*;
use crate::{body, cookie, csrf_from_page, send};
use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Request, StatusCode},
    Router,
};
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::Cursor,
    net::SocketAddr,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
use tor_ingest::{domain::cover::CoverError, services::cover_jobs::CoverObjectStore};
use tower::ServiceExt;

#[derive(Default)]
struct MemoryObjects {
    fail: AtomicBool,
    objects: Mutex<HashMap<String, Vec<u8>>>,
}

#[async_trait::async_trait]
impl CoverObjectStore for MemoryObjects {
    async fn get_bounded(&self, key: &str, max_bytes: usize) -> Result<Vec<u8>, CoverError> {
        let bytes = self
            .objects
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or(CoverError::Unavailable)?;
        if bytes.len() > max_bytes {
            return Err(CoverError::Invalid);
        }
        Ok(bytes)
    }

    async fn put_verified(&self, key: &str, bytes: &[u8]) -> Result<(), CoverError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(CoverError::Unavailable);
        }
        assert!(key.starts_with("staging/covers/variants/teams/"));
        self.objects
            .lock()
            .unwrap()
            .insert(key.to_owned(), bytes.to_vec());
        Ok(())
    }

    async fn exists_verified(
        &self,
        key: &str,
        sha256: &[u8; 32],
        size: i64,
    ) -> Result<bool, CoverError> {
        Ok(self.objects.lock().unwrap().get(key).is_some_and(|bytes| {
            let hash: [u8; 32] = Sha256::digest(bytes).into();
            hash == *sha256 && i64::try_from(bytes.len()) == Ok(size)
        }))
    }
}

async fn upload(
    app: &Router,
    path: &str,
    cookies: &str,
    csrf: &str,
    origin: &str,
    source: &[u8],
) -> StatusCode {
    const SEP: &str = "tor-team-media-test";
    let mut bytes = format!(
        "--{SEP}\r\nContent-Disposition: form-data; name=\"csrf_token\"\r\n\r\n{csrf}\r\n\
         --{SEP}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"team.png\"\r\n\
         Content-Type: image/png\r\n\r\n"
    )
    .into_bytes();
    bytes.extend_from_slice(source);
    bytes.extend_from_slice(format!("\r\n--{SEP}--\r\n").as_bytes());
    let mut request = Request::builder()
        .method("POST")
        .uri(path)
        .header(header::COOKIE, cookies)
        .header(header::ORIGIN, origin)
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={SEP}"),
        )
        .body(Body::from(bytes))
        .unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 40255))));
    app.clone().oneshot(request).await.unwrap().status()
}

#[tokio::test]
#[ignore = "requires disposable, migrated PostgreSQL tor_ci"]
async fn s026_team_media_upload_and_verified_delivery() {
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated PostgreSQL");
    assert!(url.ends_with("/tor_ci"), "never write to retained database");
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool();
    let accounts = PgAccounts::from_pool(pool.clone());
    let objects = Arc::new(MemoryObjects::default());
    let app = tor_web::router_with_postgres_reading_auth_cover_uploads(
        catalog,
        PgReader::new(pool.clone()),
        accounts.clone(),
        false,
        ORIGIN.to_owned(),
        objects.clone(),
    );
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let a = signup(&app, &format!("team-upload-{stamp}@example.invalid")).await;
    let b = signup(&app, &format!("team-review-{stamp}@example.invalid")).await;
    let digest = |cookie: &str| session_token_digest(cookie.split_once('=').unwrap().1);
    let da = digest(&a);
    let db = digest(&b);
    let owner = accounts.active_session_user(&da).await.unwrap().unwrap();
    let reviewer = accounts.active_session_user(&db).await.unwrap().unwrap();
    let id = PgTranslationTeams::new(pool.clone())
        .create(owner, &format!("Uploaded art {stamp}"), "")
        .await
        .unwrap()
        .id;
    let repo = PgTeamMedia::new(pool.clone());
    let publication = PgTeamPublication::new(pool.clone());
    let slug = PgTranslationTeams::new(pool.clone())
        .current_slug(owner, id)
        .await
        .unwrap();
    let storefront = format!("/teams/{slug}");
    let page = send(&app, "GET", &storefront, &a, "").await;
    assert_eq!(page.status(), StatusCode::OK);
    let csrf_cookie = cookie(&page, "tor-dev-csrf=");
    let html = body(page).await;
    assert!(html.contains(&format!(r#"action="/me/teams/{id}/media/cover""#)));
    assert!(html.contains(&format!(r#"action="/me/teams/{id}/media/banner""#)));
    assert!(html.contains(r#"for="team-art-cover""#));
    let csrf = csrf_from_page(&html);
    let cookies = format!("{a}; {csrf_cookie}");
    let path = format!("/me/teams/{id}/media/cover");
    let public = format!("/covers/teams/{id}/cover.webp");
    let mut source = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(RgbImage::from_pixel(80, 120, Rgb([22, 75, 120])))
        .write_to(&mut source, ImageFormat::Png)
        .unwrap();
    let source = source.into_inner();

    assert_eq!(
        upload(&app, &path, &b, &csrf, ORIGIN, &source).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        upload(&app, &path, &cookies, "bad", ORIGIN, &source).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        upload(
            &app,
            &path,
            &cookies,
            &csrf,
            "https://invalid.example",
            &source
        )
        .await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        upload(&app, &path, &cookies, &csrf, ORIGIN, b"not an image").await,
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
    assert!(repo.owner_current(owner, &da, id).await.unwrap().is_empty());
    assert!(objects.objects.lock().unwrap().is_empty());

    assert_eq!(
        upload(&app, &path, &cookies, &csrf, ORIGIN, &source).await,
        StatusCode::SEE_OTHER
    );
    let candidate = repo.owner_current(owner, &da, id).await.unwrap().remove(0);
    assert_eq!(candidate.status, "pending");
    let preview = format!("/me/teams/{id}/media/preview/{}", candidate.id);
    let pending = body(send(&app, "GET", &storefront, &a, "").await).await;
    assert!(pending.contains("На проверке"));
    assert!(pending.contains(&format!(r#"href="{preview}""#)));
    assert!(!pending.contains(&format!(r#"action="{path}""#)));
    assert_eq!(
        send(&app, "GET", &preview, &b, "").await.status(),
        StatusCode::NOT_FOUND
    );
    let owner_preview = send(&app, "GET", &preview, &a, "").await;
    assert_eq!(owner_preview.status(), StatusCode::OK);
    assert_eq!(owner_preview.headers()[header::CONTENT_TYPE], "image/webp");
    assert_eq!(owner_preview.headers()[header::CACHE_CONTROL], "no-store");
    let verified = to_bytes(owner_preview.into_body(), 8 * 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(Sha256::digest(&verified).as_slice(), candidate.sha256);

    publication
        .set_team_public(owner, &da, id, true)
        .await
        .unwrap();
    assert_eq!(
        send(&app, "GET", &public, "", "").await.status(),
        StatusCode::NOT_FOUND
    );
    book_creation_fixture::sql(
        &url,
        &format!(
            "INSERT INTO account_roles(user_id,role,is_active)
             VALUES({reviewer},'moderator',TRUE)
             ON CONFLICT (user_id,role) DO UPDATE SET is_active=TRUE
             RETURNING user_id"
        ),
    );
    let guest = body(send(&app, "GET", &storefront, "", "").await).await;
    assert!(!guest.contains(&public));
    assert!(!guest.contains(&preview));
    assert!(!guest.contains("team-storefront__art-form"));
    let queue_path = "/moderation/teams/media";
    assert_eq!(
        send(&app, "GET", queue_path, &a, "").await.status(),
        StatusCode::FORBIDDEN
    );
    let review_page = send(&app, "GET", queue_path, &b, "").await;
    assert_eq!(review_page.status(), StatusCode::OK);
    let review_cookie = cookie(&review_page, "tor-dev-csrf=");
    let review_html = body(review_page).await;
    let review_csrf = csrf_from_page(&review_html);
    let review_cookies = format!("{b}; {review_cookie}");
    let review_preview = format!("{queue_path}/{}/preview", candidate.id);
    let decision = format!("{queue_path}/{}/decision", candidate.id);
    assert!(review_html.contains(&review_preview));
    assert!(!review_html.contains(&candidate.storage_key));
    assert_eq!(
        send(&app, "GET", &review_preview, &b, "").await.status(),
        StatusCode::OK
    );
    assert_eq!(
        send(&app, "GET", &review_preview, &a, "").await.status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(
            &app,
            "POST",
            &decision,
            &review_cookies,
            "csrf_token=bad&action=approve"
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    let reject = format!("csrf_token={review_csrf}&action=reject&reason=");
    assert_eq!(
        send(&app, "POST", &decision, &review_cookies, &reject)
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let approve = format!("csrf_token={review_csrf}&action=approve");
    objects
        .objects
        .lock()
        .unwrap()
        .get_mut(&candidate.storage_key)
        .unwrap()[0] ^= 1;
    assert_eq!(
        send(&app, "POST", &decision, &review_cookies, &approve)
            .await
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    objects
        .objects
        .lock()
        .unwrap()
        .get_mut(&candidate.storage_key)
        .unwrap()[0] ^= 1;
    assert_eq!(
        send(&app, "POST", &decision, &review_cookies, &approve)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        send(&app, "GET", &review_preview, &b, "").await.status(),
        StatusCode::NOT_FOUND
    );
    let guest = body(send(&app, "GET", &storefront, "", "").await).await;
    assert!(guest.contains(&format!(r#"src="{public}""#)));
    assert!(!guest.contains("team-storefront__art-form"));
    assert!(!guest.contains(&preview));
    let published = send(&app, "GET", &public, "", "").await;
    assert_eq!(published.status(), StatusCode::OK);
    assert_eq!(published.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        to_bytes(published.into_body(), 8 * 1024 * 1024)
            .await
            .unwrap(),
        verified
    );

    objects.fail.store(true, Ordering::SeqCst);
    assert_eq!(
        upload(&app, &path, &cookies, &csrf, ORIGIN, &source).await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(repo.public_current(id).await.unwrap()[0].id, candidate.id);
    assert_eq!(
        send(&app, "GET", &public, "", "").await.status(),
        StatusCode::OK
    );
    let failed = body(send(&app, "GET", &storefront, &a, "").await).await;
    assert!(failed.contains("Загрузка не удалась"));
    assert!(failed.contains(&format!(r#"src="{preview}""#)));
    assert!(failed.contains(&format!(r#"action="{path}""#)));
    objects.fail.store(false, Ordering::SeqCst);
    objects
        .objects
        .lock()
        .unwrap()
        .get_mut(&candidate.storage_key)
        .unwrap()[0] ^= 1;
    assert_eq!(
        send(&app, "GET", &public, "", "").await.status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    publication
        .set_team_public(owner, &da, id, false)
        .await
        .unwrap();
    assert_eq!(
        send(&app, "GET", &public, "", "").await.status(),
        StatusCode::NOT_FOUND
    );
    accounts.revoke_session(&da).await.unwrap();
    assert_eq!(
        send(&app, "GET", &preview, &a, "").await.status(),
        StatusCode::UNAUTHORIZED
    );
}
