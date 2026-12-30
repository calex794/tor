//! D-05 / BR-060: actor-owned historical Layer FREE SINGLE edition.
//! Never use the public /reader or /free-grant routes to bypass Book deindexing.
//! The immutable archive identity and history originate in D + B PostgreSQL.
use super::{
    private_response, session_token_digest, sign, verified_grant, FreeGrant, FreeGrantState,
};
use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{Html, IntoResponse, Response},
    Json,
};
use tor_contracts::paid_delivery::PositiveId;
use tor_reading::repositories::free_s3_ref::FreeS3Ref;

pub(super) mod asset;
mod encrypted;
pub use asset::with_encrypted_layer_asset_source;
pub use encrypted::with_encrypted_layer_source;

fn deny(code: StatusCode) -> Response {
    private_response(code, &[])
}

fn csrf_valid(cookies: &super::CookiePolicy, headers: &HeaderMap) -> bool {
    headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) == Some(cookies.origin.as_str())
        && cookies.same_origin(headers)
        && headers
            .get("x-csrf-token")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|token| cookies.valid_csrf(headers, token))
}

async fn actor(state: &FreeGrantState, headers: &HeaderMap) -> Result<PositiveId, StatusCode> {
    let session = state
        .cookies
        .session_token(headers)
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let id = state
        .accounts
        .active_session_user(&session_token_digest(&session))
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::UNAUTHORIZED)?;
    PositiveId::new(id).map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}

/// Signed SINGLE is only possible for a verified frozen edition backed by
/// precisely the author-written S3 object. Neither the browser nor a
/// storefront version selects the object, bucket or publication version.
async fn authorized_free_source(
    actor: PositiveId,
    state: &FreeGrantState,
    chapter: PositiveId,
) -> Result<Option<FreeS3Ref>, StatusCode> {
    let Some(version) = state
        .layer
        .archived_free_version(actor, chapter)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
    else {
        return Ok(None);
    };
    let record = state
        .references
        .archived_free_single_metadata_only(chapter.get(), version.get())
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let Some(record) = record else {
        // A verified active PACK edition requires an actor-scoped range
        // gateway; never sign a stale SINGLE or a full PACK instead.
        return Ok(None);
    };
    if record.size_bytes == 0 || record.size_bytes > 200_000 || record.bucket != state.bucket {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    Ok(Some(record))
}

fn shell(chapter: i64, csrf: &str, origin: &str) -> Html<String> {
    let content = format!(
        r#"<section class="section reader-page reader-private reader-paid"
          data-layer-free-reader data-chapter-id="{chapter}"
          data-csrf-token="{csrf}" data-s3-origin="{origin}">
          <header class="reader-topbar" aria-label="Архивное чтение Layer">
            <a class="reader-topbar__back" href="/me/library/layers" aria-label="К моим пакетам">
              ← <span class="reader-topbar__back-label">К моим пакетам</span>
            </a>
            <div class="reader-topbar__title"><span class="reader-topbar__chapter">Архив Layer</span></div>
            <div class="reader-topbar__actions"><!--READER_DISPLAY_ACTIONS--></div>
          </header>
          <div class="container reader-width">
            <p class="reader-page__meta" data-layer-archive="1">
              Удалена с сайта · доступна вам в архиве Layer
            </p>
            <h1 class="reader-page__title">Бесплатная глава</h1>
            <p data-layer-free-status role="status">{script_hint}</p>
            <article class="chapter-content reader-markdown reader-paid__content"
              data-layer-free-content aria-label="Архивный текст главы"></article>
          </div>
          <script type="module" src="/assets/layer-free-reader.mjs"></script>
        </section>"#,
        script_hint = crate::pages::reader_shell::SCRIPT_HINT,
        csrf = crate::pages::escape_html(csrf),
        origin = crate::pages::escape_html(origin),
    );
    crate::pages::reader_shell::render(
        "Архивная бесплатная глава — Layer",
        "Архивная глава по подписке Layer.",
        &content,
    )
}

/// GET contains no object URL, version, SHA, body or secret. D is checked
/// before even the generic private shell can be enumerated.
pub(super) async fn page(
    State(state): State<FreeGrantState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    let Ok(chapter) = PositiveId::new(id) else {
        return deny(StatusCode::NOT_FOUND);
    };
    let actor = match actor(&state, &headers).await {
        Ok(actor) => actor,
        Err(status) => return deny(status),
    };
    // The shell is transport-neutral. A valid historical Layer free V1
    // might now live in a verified PACK, with no SINGLE receipt. The shell
    // contains no text or storage capability; each transport separately
    // reauthorizes D/B/G before releasing bytes.
    match state.layer.archived_free_version(actor, chapter).await {
        Ok(Some(_)) => {}
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    let mut response = private_response(shell(id, &csrf, &state.s3_origin), &cookies);
    let csp = format!(
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; \
         connect-src 'self' {}; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
        state.s3_origin,
    );
    let Ok(value) = HeaderValue::from_str(&csp) else {
        return deny(StatusCode::SERVICE_UNAVAILABLE);
    };
    response
        .headers_mut()
        .insert("content-security-policy", value);
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
}

/// POST requires a real same-origin browser Origin and double-submit CSRF.
/// It reauthorizes actor, D term and exact S3 identity AFTER slow signing.
pub(super) async fn grant(
    State(state): State<FreeGrantState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    source: Option<axum::Extension<encrypted::LayerEncryptedSource>>,
    assets: Option<axum::Extension<asset::LayerAssetSource>>,
) -> Response {
    let actor = match actor(&state, &headers).await {
        Ok(actor) => actor,
        Err(status) => return deny(status),
    };
    if !csrf_valid(&state.cookies, &headers) {
        return deny(StatusCode::FORBIDDEN);
    }
    let Ok(chapter) = PositiveId::new(id) else {
        return deny(StatusCode::NOT_FOUND);
    };
    if let Some(axum::Extension(source)) = source {
        let illustrated = assets.is_some()
            && headers
                .get("x-tor-layer-assets")
                .is_some_and(|value| value == "same-origin-v1");
        match source
            .serve(&state, &headers, actor, chapter, illustrated)
            .await
        {
            Ok(Some(response)) => {
                let edition = response
                    .headers()
                    .get("x-tor-free-version-id")
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.parse::<i64>().ok());
                return match edition {
                    Some(edition) => archive_delivery(response, &state, &headers, edition),
                    None => response,
                };
            }
            Ok(None) => {}
            Err(status) => return deny(status),
        }
    }
    let result = verified_grant::issue(
        || authorized_free_source(actor, &state, chapter),
        |record| sign(&state, record),
    )
    .await;
    let (record, signed) = match result {
        Ok(grant) => grant,
        Err(status) => return deny(status),
    };
    let mut response = private_response(
        Json(FreeGrant {
            schema: "tor.layer-free-s3-grant.v1",
            chapter_id: record.chapter_id.to_string(),
            version_id: record.version_id.to_string(),
            url: signed,
            sha256: hex::encode(record.sha256),
            size_bytes: record.size_bytes,
        }),
        &[],
    );
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    archive_delivery(response, &state, &headers, record.version_id)
}

fn archive_delivery(
    response: Response,
    state: &FreeGrantState,
    headers: &HeaderMap,
    edition: i64,
) -> Response {
    crate::flow_exposure::delivered(
        response,
        edition,
        state
            .cookies
            .session_token(headers)
            .map(|token| session_token_digest(&token)),
        crate::flow_exposure::ReadingSource::Archive,
    )
}

pub(super) async fn script() -> impl IntoResponse {
    (
        [
            (
                header::CONTENT_TYPE,
                "application/javascript; charset=utf-8",
            ),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        {
            static JS: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
                crate::pages::reader_shell::versioned_script(include_str!(
                    "../../assets/newboo-layer-free-reader.mjs"
                ))
            });
            JS.as_str()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_shell_escapes_data_and_never_contains_a_storage_capability() {
        let html = shell(42, "fake<script>", "https://bucket.example.test").0;
        assert!(html.contains("data-layer-free-reader"));
        assert!(html.contains("data-chapter-id=\"42\""));
        assert!(html.contains("fake&lt;script&gt;"));
        assert!(!html.contains("fake<script>"));
        assert!(!html.contains("X-Amz-Signature"));
        assert!(!html.contains("purchase_id"));
        assert!(!html.contains("dek_b64u"));
        assert!(html.contains("Удалена с сайта"));
    }

    #[test]
    fn signed_layer_free_grant_requires_real_origin_and_double_submit_csrf() {
        let cookies = super::super::CookiePolicy {
            secure: false,
            origin: "https://tor.example.test".to_owned(),
        };
        let token = "A".repeat(43);
        let mut headers = HeaderMap::new();
        headers.insert(header::ORIGIN, "https://tor.example.test".parse().unwrap());
        headers.insert("x-csrf-token", token.parse().unwrap());
        headers.insert(
            header::COOKIE,
            format!("tor-dev-csrf={token}").parse().unwrap(),
        );
        assert!(csrf_valid(&cookies, &headers));

        headers.insert(
            header::ORIGIN,
            "https://foreign.example.test".parse().unwrap(),
        );
        assert!(!csrf_valid(&cookies, &headers));
        headers.insert(header::ORIGIN, "https://tor.example.test".parse().unwrap());
        headers.insert("x-csrf-token", "B".repeat(43).parse().unwrap());
        assert!(!csrf_valid(&cookies, &headers));
        headers.insert("x-csrf-token", token.parse().unwrap());
        headers.insert("sec-fetch-site", "cross-site".parse().unwrap());
        assert!(!csrf_valid(&cookies, &headers));
        headers.remove("sec-fetch-site");
        headers.remove(header::ORIGIN);
        assert!(!csrf_valid(&cookies, &headers));
    }
}
