//! DIRECT-03: exercise the configured hybrid shell and POST on real PG/S3.
use super::*;

pub(super) fn router(
    catalog: &PgCatalog,
    accounts: &PgAccounts,
    delivery: &Arc<PgPrivateDelivery<S3PrivateStore>>,
    packs: &S3EncryptedPackStore,
) -> Router {
    let base = tor_web::router_with_postgres_reading_auth_paid_grants_browser(
        catalog.clone(),
        PgReader::new(catalog.pool().clone()),
        accounts.clone(),
        false,
        ORIGIN.to_owned(),
        (delivery.clone(), ENDPOINT.to_owned()),
        None,
    )
    .unwrap();
    tor_web::free_reader_http::VerifiedReaderRuntime::new((
        Arc::new(PgSelectedChapterSource::new(
            delivery.clone(),
            Arc::new(packs.clone()),
        )),
        delivery.clone(),
    ))
    .with_direct_single(
        Arc::new(PgSelectedSingleDelivery::new(delivery.clone())),
        ENDPOINT.to_owned(),
    )
    .unwrap()
    .attach_configured(base, accounts.clone(), (false, ORIGIN.to_owned()))
    .unwrap()
}

pub(super) async fn verify(
    app: &Router,
    member: &EncryptedPackMember,
    (purchase, session, csrf): (i64, &str, &str),
    single: bool,
) {
    let chapter = member.pinned.chapter_id.get();
    let page = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/read/paid/{chapter}?purchase_id={purchase}"))
                .header(header::COOKIE, format!("tor-dev-session={session}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(page.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(page.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(!html.contains("PACK catalog member 2"));
    assert_eq!(html.contains("data-paid-verified-source=\"1\""), !single);
    let body = json!({"purchase_id": purchase.to_string()}).to_string();
    let grant = post_grant(app, chapter, Some(session), Some(csrf), ORIGIN, &body).await;
    if single {
        assert_eq!(grant.status(), StatusCode::OK);
        let wire = decode(grant).await;
        assert_eq!(wire["version_id"], member.pinned.version_id.wire());
        assert_eq!(wire["schema"], "tor.paid_delivery.v1");
    } else {
        assert_eq!(grant.status(), StatusCode::CONFLICT);
        assert!(to_bytes(grant.into_body(), 8192).await.unwrap().is_empty());
        exact(
            request(app, chapter, session, csrf, &body).await,
            member.pinned.version_id,
        )
        .await;
    }
}
