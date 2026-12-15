//! Same assembled reader for open encrypted SINGLE and selected PACK.
use super::*;
use tor_storage::repositories::free_chapter_s3::S3FreeChapterStore;

pub(super) fn routers(
    catalog: &PgCatalog,
    client: &Client,
    delivery: &Arc<PgPrivateDelivery<S3PrivateStore>>,
    packs: &S3EncryptedPackStore,
) -> (Router, Router) {
    let accounts = PgAccounts::from_pool(catalog.pool().clone());
    let base = tor_web::router_with_postgres_reading_auth(
        catalog.clone(),
        PgReader::new(catalog.pool().clone()),
        accounts.clone(),
        false,
        ORIGIN.to_owned(),
    )
    .merge(
        tor_web::free_reader_http::router(
            accounts.clone(),
            false,
            ORIGIN.to_owned(),
            S3FreeChapterStore::new(client.clone(), STORE.to_owned()).unwrap(),
            STORE.to_owned(),
            ENDPOINT.to_owned(),
        )
        .unwrap(),
    );
    let assemble = |pack_store: Arc<dyn EncryptedPackFrameStore>| {
        tor_web::free_reader_http::with_selected_reader_and_assets(
            base.clone(),
            accounts.clone(),
            false,
            ORIGIN.to_owned(),
            (
                Arc::new(PgSelectedChapterSource::new(delivery.clone(), pack_store)),
                delivery.clone(),
            ),
        )
    };
    (
        assemble(Arc::new(packs.clone())),
        assemble(Arc::new(FailingRange)),
    )
}

async fn get(app: &Router, path: &str) -> Response {
    app.clone()
        .oneshot(
            Request::builder()
                .uri(path)
                .header(header::ORIGIN, ORIGIN)
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap()
}

pub(super) async fn verify(app: &Router, member: &EncryptedPackMember, available: bool) {
    let chapter = member.pinned.chapter_id.get();
    let version = member.pinned.version_id.get();
    let page = get(app, &format!("/reader/{chapter}")).await;
    assert_eq!(page.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(page.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("data-free-asset-source=\"1\""));
    assert!(!html.contains("data-free-cipher-origin="));
    let grant = get(
        app,
        &format!("/api/v1/chapters/{chapter}/free-cipher-grant?version_id={version}"),
    )
    .await;
    assert_eq!(grant.status(), StatusCode::NOT_FOUND);
    let body = get(
        app,
        &format!("/api/v1/chapters/{chapter}/free-grant?format=source"),
    )
    .await;
    if available {
        assert_eq!(body.status(), StatusCode::OK);
        assert_eq!(body.headers()["x-tor-free-version-id"], version.to_string());
        assert_eq!(
            to_bytes(body.into_body(), 200_000).await.unwrap().as_ref(),
            "PACK catalog member 1 😀".as_bytes()
        );
    } else {
        assert_eq!(body.status(), StatusCode::SERVICE_UNAVAILABLE);
        let bytes = to_bytes(body.into_body(), 200_000).await.unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("PACK catalog member 1"));
    }
}
