//! Public chapter reading and the S005 paid metadata paywall.
use super::{auth_cookies, pages, seo_http::chapter_publication::ChapterPublication, AppState};
use crate::paid_grants_http::admin_reader::{self, AdminReaderOrigin};
use axum::{
    extract::{OriginalUri, Path, Query, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    response::Response,
};
use tor_accounts::services::security::session_token_digest;
use tor_commerce::repositories::admin_reader_entitlements::PgAdministratorReaderEntitlements;
use tor_contracts::paid_delivery::{Actor, PositiveId};
use tor_discussions::repositories::public_chapter_comments::{ListError, PgPublicChapterComments};
use tor_reading::repositories::free_open_capture::PgFreeOpenCapture;

mod encrypted_free;
mod paid_destination;
pub(crate) use encrypted_free::EncryptedFreeShell;

type ReaderRouteSources = (
    OriginalUri,
    Option<axum::Extension<crate::author_chapter_http::FreeContent>>,
    Option<axum::Extension<EncryptedFreeShell>>,
    Option<axum::Extension<AdminReaderOrigin>>,
);

pub(super) async fn routed_reader_page(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    Query(mut query): Query<PublicIssueQuery>,
    headers: HeaderMap,
    method: Method,
    observation: crate::editorial_http::display::Issuer,
    (OriginalUri(uri), source, cipher_reader, admin_origin): ReaderRouteSources,
) -> Response {
    query.canonical_navigation = uri.query().is_none();
    let publication = ChapterPublication::configured(&state, source.map(|source| source.0))
        .filter(|_| crate::seo_http::chapter_publication::matches_reader(id, &uri));
    let mut response = reader_page(
        State(state),
        Path(id),
        Query(query),
        headers,
        method,
        observation,
        (
            publication,
            cipher_reader.map(|reader| reader.0),
            admin_origin.map(|origin| origin.0),
        ),
    )
    .await;
    response
        .headers_mut()
        .entry("x-robots-tag")
        .or_insert(HeaderValue::from_static("noindex, nofollow"));
    response
}

pub(crate) fn is_speculative_navigation(headers: &HeaderMap) -> bool {
    ["sec-purpose", "purpose"].into_iter().any(|name| {
        headers.get_all(name).iter().any(|value| {
            value.to_str().is_ok_and(|value| {
                value.split([';', ',']).any(|purpose| {
                    purpose.trim().eq_ignore_ascii_case("prefetch")
                        || purpose.trim().eq_ignore_ascii_case("prerender")
                })
            })
        })
    })
}

/// A cookie is not an entitlement: PgReader rechecks session, account and
/// grant in the SAME statement that returns a chapter body or Book metadata.
pub(super) fn reader_session_digest(state: &AppState, headers: &HeaderMap) -> Option<[u8; 32]> {
    let (_, cookies) = state.follow_control.as_ref()?.browser_context();
    let token = cookies.session_token(headers)?;
    Some(session_token_digest(&token))
}

/// E-12: non-authoritative display-only issue result; no persistence on GET.
#[derive(Default, serde::Deserialize)]
pub(super) struct PublicIssueQuery {
    pub issue: Option<String>,
    pub comment: Option<String>,
    pub comments_after: Option<i64>,
    #[serde(skip)]
    canonical_navigation: bool,
}

/// Only a live A administrator with either an authorized unsealed current
/// edition or a sealed B/G paid edition may reach the private admin reader.
/// No role, version, purchase identity or private metadata comes from a query.
async fn administrator_private_view(
    state: &AppState,
    headers: &HeaderMap,
    id: u64,
    admin_origin: Option<&AdminReaderOrigin>,
) -> Result<Option<Response>, StatusCode> {
    if !state.private_admin_reader_enabled {
        return Ok(None);
    }
    let Some(control) = state.follow_control.as_ref() else {
        return Ok(None);
    };
    let (accounts, cookies) = control.browser_context();
    let Some(session) = cookies.session_token(headers) else {
        return Ok(None);
    };
    let digest = session_token_digest(&session);
    let actor = accounts
        .session_actor(&digest)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let Some(actor) = actor.filter(|actor| actor.administrator) else {
        return Ok(None);
    };
    let chapter_id = i64::try_from(id)
        .ok()
        .and_then(|raw| PositiveId::new(raw).ok());
    let Some(chapter_id) = chapter_id else {
        return Ok(None);
    };
    let actor_id =
        PositiveId::new(actor.actor.user_id.get()).map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let authority = PgAdministratorReaderEntitlements::new(accounts.pool().clone(), digest);
    // The operator-validated origin is supplied by the same router that
    // mounts the paid grants. No request parameter or inferred host is used.
    let origin = admin_origin
        .filter(|_| state.private_admin_sealed_reader_enabled)
        .map(|origin| origin.0.as_str());
    admin_reader::authorized_view(
        &authority,
        Actor { user_id: actor_id },
        chapter_id,
        cookies,
        headers,
        origin,
    )
    .await
    .map(|response| {
        response.map(|mut response| {
            response.headers_mut().insert(
                "x-robots-tag",
                HeaderValue::from_static("noindex, nofollow"),
            );
            response
        })
    })
}

/// C-10: successful and denied reading both use no-store and strict CSP.
pub(super) async fn reader_page(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    Query(query): Query<PublicIssueQuery>,
    headers: HeaderMap,
    method: Method,
    observation: crate::editorial_http::display::Issuer,
    sources: (
        Option<ChapterPublication>,
        Option<EncryptedFreeShell>,
        Option<AdminReaderOrigin>,
    ),
) -> Response {
    let (publication, cipher_reader, admin_origin) = sources;
    // An error response keeps browsers from reusing a speculative response
    // on the real navigation, when the server can record the rendered edition.
    if is_speculative_navigation(&headers) {
        return auth_cookies::private_response(StatusCode::FORBIDDEN, &[]);
    }
    let Some(reader) = state.reader.as_ref() else {
        return auth_cookies::private_response(StatusCode::NOT_FOUND, &[]);
    };
    let digest = reader_session_digest(&state, &headers);
    // The guard is released on every return path, including cancellation.
    let _reading = crate::seo_http::reader_activity::READERS.enter();
    // SEO is an anonymous canonical rendering only. Never replace the
    // session-bound reader, purchase, or excerpt decision with SEO evidence.
    let publication = publication.filter(|_| digest.is_none());
    let proof = match publication.as_ref() {
        Some(config) => match config
            .prepare(
                &state,
                id,
                cipher_reader
                    .as_ref()
                    .and_then(EncryptedFreeShell::seo_source),
            )
            .await
        {
            Ok(proof) => proof,
            Err(_) => return auth_cookies::private_response(StatusCode::SERVICE_UNAVAILABLE, &[]),
        },
        None => None,
    };
    let resolved = if let Some(proof) = &proof {
        Ok(Some((proof.chapter().clone(), false)))
    } else {
        reader
            .public_chapter_with_transport_for_session(id, digest.as_ref())
            .await
    };
    let (resolved, pending_read) = match resolved {
        Ok(None) if digest.is_some() => (
            reader
                .pending_chapter_with_transport_for_session(id, digest.as_ref())
                .await,
            true,
        ),
        other => (other, false),
    };
    let (chapter, requires_same_origin) = match resolved {
        Ok(Some(chapter)) => chapter,
        Ok(None) => {
            // Never render a restricted guest as a bodyless full-reader shell.
            // The excerpt query independently rechecks the exact live ACL.
            match reader.guest_chapter_excerpt(id, digest.as_ref()).await {
                Ok(Some(excerpt)) => return guest_excerpt_response(&excerpt, digest.is_none()),
                Ok(None) => {}
                Err(_) => {
                    return auth_cookies::private_response(StatusCode::SERVICE_UNAVAILABLE, &[])
                }
            }
            // NEwBOO parity: the same ordinary /reader link works for an
            // administrator on hidden/held sealed chapters and unsealed drafts.
            // Guests and ordinary readers retain the public paywall/404.
            match administrator_private_view(&state, &headers, id, admin_origin.as_ref()).await {
                Ok(Some(view)) => return view,
                Ok(None) => {}
                Err(status) => return auth_cookies::private_response(status, &[]),
            }
            match reader
                .direct_paid_chapter_preview_for_session(id, digest.as_ref())
                .await
            {
                Ok(Some(preview)) => {
                    if query.canonical_navigation && method == Method::GET {
                        match paid_destination::resolve(&state, digest.as_ref(), id).await {
                            Ok(Some(target)) => return target,
                            Ok(None) => {}
                            Err(status) => return auth_cookies::private_response(status, &[]),
                        }
                    }
                    let page = if state.paid_checkout_browser {
                        pages::paid_chapter_paywall_checkout(&preview, Some(id))
                    } else {
                        pages::paid_chapter_paywall(&preview)
                    };
                    let page = if digest.is_none() {
                        pages::seo_head::attach_preview(
                            page,
                            &pages::seo_head::chapter_preview_head(
                                id,
                                &preview.book_title,
                                &preview.chapter_title,
                                true,
                            ),
                        )
                    } else {
                        page
                    };
                    let mut response = auth_cookies::private_response(page, &[]);
                    response.headers_mut().insert(
                        "x-robots-tag",
                        axum::http::HeaderValue::from_static("noindex, nofollow"),
                    );
                    return response;
                }
                Ok(None) => return auth_cookies::private_response(StatusCode::NOT_FOUND, &[]),
                Err(_) => {
                    return auth_cookies::private_response(StatusCode::SERVICE_UNAVAILABLE, &[])
                }
            }
        }
        Err(_) => return auth_cookies::private_response(StatusCode::SERVICE_UNAVAILABLE, &[]),
    };
    if !tor_reading::domain::renderer::valid_reader_length(&chapter.body_markdown) {
        return auth_cookies::private_response(StatusCode::PAYLOAD_TOO_LARGE, &[]);
    }
    let transport = if chapter.body_markdown.is_empty() && proof.is_none() {
        match cipher_reader.as_ref() {
            Some(reader) => match reader
                .current_transport(
                    id,
                    chapter.version_id,
                    digest.as_ref(),
                    requires_same_origin,
                )
                .await
            {
                Ok(transport) => transport,
                Err(status) => return auth_cookies::private_response(status, &[]),
            },
            None => pages::FreeReaderTransport::Legacy(requires_same_origin),
        }
    } else {
        pages::FreeReaderTransport::Legacy(requires_same_origin)
    };
    let asset_source = matches!(transport, pages::FreeReaderTransport::CipherAssets { .. });
    let cipher_origin = match transport {
        pages::FreeReaderTransport::Cipher { origin, .. } => Some(origin),
        _ => None,
    };
    let mut verified_open_actor = None;
    let mut progress_csrf = None;
    let mut progress_cookies = Vec::new();
    if method == Method::GET
        && let Some(catalog) = state.postgres.as_ref()
    {
        // If verification is unavailable, omit optional analytics. Never
        // misclassify an authenticated reader as an anonymous visitor.
        let actor = match state.follow_control.as_ref() {
            Some(control) => match control.verified_reader(&headers).await {
                Ok(actor) => actor,
                Err(_) => {
                    if requires_same_origin
                        || proof.is_some()
                        || cipher_origin.is_some()
                        || asset_source
                    {
                        return auth_cookies::private_response(
                            StatusCode::SERVICE_UNAVAILABLE,
                            &[],
                        );
                    }
                    return auth_cookies::private_response(
                        pages::reader_with_login_link(&chapter, Some(id)),
                        &[],
                    );
                }
            },
            None => None,
        };
        if proof.is_some() && actor.is_some() {
            return auth_cookies::private_response(StatusCode::SERVICE_UNAVAILABLE, &[]);
        }
        verified_open_actor = actor;
        // Only verified sessions may receive a CSRF pair for the existing
        // actor-bound PUT /api/v1/me/progress/free endpoint.
        if actor.is_some()
            && let Some(control) = state.follow_control.as_ref()
        {
            let (_, policy) = control.browser_context();
            let (csrf, cookies) = policy.csrf_for_page(&headers);
            progress_csrf = Some(csrf);
            progress_cookies = cookies;
        }
        if let Ok(chapter_id) = i64::try_from(id)
            && let Err(error) =
                tor_reading::repositories::book_stats::PgBookStats::new(catalog.pool())
                    .record_open(chapter_id, actor)
                    .await
        {
            tracing::warn!(?error, "book statistics open not recorded");
        }
    }
    // E-02/S011: comments are scoped to the currently published *free*
    // edition. Querying the canonical E tables never inherits book-level or
    // purchased chapter visibility, and keyset reading stays bounded.
    let discussion = if !pending_read
        && let Some(catalog) = state.postgres.as_ref()
    {
        let (Ok(chapter_id), Ok(version_id)) =
            (i64::try_from(id), i64::try_from(chapter.version_id))
        else {
            return auth_cookies::private_response(StatusCode::NOT_FOUND, &[]);
        };
        let store = PgPublicChapterComments::new(catalog.pool());
        let listed = store
            .list_free_for_session(
                chapter_id,
                version_id,
                query.comments_after,
                25,
                digest.as_ref(),
            )
            .await;
        match listed {
            Ok(Some(comments)) => Some(comments),
            Ok(None) => return auth_cookies::private_response(StatusCode::NOT_FOUND, &[]),
            Err(ListError::Invalid) => {
                return auth_cookies::private_response(StatusCode::BAD_REQUEST, &[]);
            }
            Err(ListError::Unavailable) => {
                return auth_cookies::private_response(StatusCode::SERVICE_UNAVAILABLE, &[]);
            }
        }
    } else {
        None
    };
    let html = pages::reader_with_public_transport(
        &chapter,
        Some(id),
        progress_csrf.as_deref(),
        query.issue.as_deref(),
        discussion.as_ref(),
        query.comment.as_deref(),
        transport,
    );
    let html = if !pending_read
        && let (Some(actor), Some(catalog)) = (verified_open_actor, state.postgres.as_ref())
    {
        let ids = (chapter.book_id as i64, id as i64);
        let authoring = tor_books::repositories::postgres::PgAuthoring::new(catalog.pool());
        crate::author_chapter_http::reader_link::decorate(authoring, actor, ids, html).await
    } else {
        html
    };
    let html = if !pending_read
        && let Some(editorial) = &state.editorial
    {
        editorial
            .attach(
                &headers,
                tor_contracts::exposure::PromotionSlot::ChapterEndFree,
                i64::try_from(chapter.book_id).ok(),
                html,
                crate::editorial_http::display::issuer(&observation),
            )
            .await
    } else {
        html
    };
    if let (Some(config), Some(proof)) = (publication, proof) {
        // Persist only after the actual public reader, including discussion
        // and editorial rendering. A changed live edition must not escape
        // as a stale full body or an indexable response.
        return match config.publish(&state, &proof, html).await {
            Ok(response) => {
                crate::recommendation_http::visits::book_response(response, chapter.book_id, 1)
            }
            Err(_) => auth_cookies::private_response(StatusCode::SERVICE_UNAVAILABLE, &[]),
        };
    }
    // A pending-removal shell must still match the exact live edition and
    // session after transport selection and all asynchronous decoration.
    if pending_read {
        match reader
            .pending_chapter_with_transport_for_session(id, digest.as_ref())
            .await
        {
            Ok(Some((current, true))) if current == chapter => {}
            Ok(_) => return auth_cookies::private_response(StatusCode::NOT_FOUND, &[]),
            Err(_) => {
                return auth_cookies::private_response(StatusCode::SERVICE_UNAVAILABLE, &[])
            }
        }
    }
    let mut response = auth_cookies::private_response(html, &progress_cookies);
    let policy = match cipher_origin {
        Some(origin) => free_reader_csp_for_origin(Some(origin)),
        None => free_reader_csp(
            cfg!(feature = "s3-free")
                && chapter.body_markdown.is_empty()
                && !requires_same_origin
                && !asset_source,
        ),
    };
    let csp = match policy {
        Ok(value) => value,
        Err(error) => return auth_cookies::private_response(error, &[]),
    };
    response
        .headers_mut()
        .insert("content-security-policy", csp);
    if requires_same_origin {
        response
            .headers_mut()
            .insert(header::VARY, HeaderValue::from_static("Cookie"));
        response.headers_mut().insert(
            "x-robots-tag",
            HeaderValue::from_static("noindex, nofollow"),
        );
    }
    // Record only a successfully rendered plaintext FREE chapter, using the
    // server-selected exact version, never a book bookmark or TOC preview.
    // S3 bodyless HTML is merely a shell: its reader confirms after SHA check.
    if method == Method::GET
        && !chapter.body_markdown.is_empty()
        && let (Some(actor), Some(catalog), Ok(chapter_id), Ok(version_id)) = (
            verified_open_actor,
            state.postgres.as_ref(),
            i64::try_from(id),
            i64::try_from(chapter.version_id),
        )
    {
        match PgFreeOpenCapture::new(catalog.pool().clone())
            .record_for_session(actor, chapter_id, version_id, digest.as_ref())
            .await
        {
            Ok(true) => {
                if !pending_read && let Some(binding) = digest {
                    let page = crate::flow_exposure::ReadingPage {
                        edition: version_id,
                        binding,
                    };
                    response.extensions_mut().insert(page);
                }
            }
            Err(_) if pending_read => {
                return auth_cookies::private_response(StatusCode::SERVICE_UNAVAILABLE, &[])
            }
            Ok(false) if pending_read => {
                return auth_cookies::private_response(StatusCode::NOT_FOUND, &[])
            }
            Err(error) => tracing::warn!(?error, "exact FREE open not recorded"),
            Ok(false) => {}
        }
    }
    // Full anonymous HTML is an independent per-render scope. Excerpts,
    // denied pages and bodyless shells never receive this marker.
    if method == Method::GET
        && digest.is_none()
        && !requires_same_origin
        && !chapter.body_markdown.trim().is_empty()
        && let Ok(edition) = i64::try_from(chapter.version_id)
    {
        response
            .extensions_mut()
            .insert(crate::flow_exposure::ScopedReading {
                edition,
                binding: None,
                source: crate::flow_exposure::ReadingSource::Guest,
            });
    }
    if pending_read {
        response
    } else {
        crate::recommendation_http::visits::book_response(response, chapter.book_id, 1)
    }
}

/// No full reader, open/progress evidence, comment/quote data or provider grant
/// is reachable through this early-return response. Both GET and HEAD use
/// the same private cache and indexing policy.
fn guest_excerpt_response(
    excerpt: &tor_reading::services::GuestChapterExcerpt,
    anonymous: bool,
) -> Response {
    let csp = match free_reader_csp(false) {
        Ok(value) => value,
        Err(status) => return auth_cookies::private_response(status, &[]),
    };
    let html = pages::guest_chapter(excerpt);
    let html = if anonymous {
        pages::seo_head::attach_preview(
            html,
            &pages::seo_head::chapter_preview_head(
                excerpt.chapter_id,
                &excerpt.book_title,
                &excerpt.chapter_title,
                false,
            ),
        )
    } else {
        html
    };
    let mut response = auth_cookies::private_response(html, &[]);
    let headers = response.headers_mut();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    headers.insert(header::VARY, HeaderValue::from_static("Cookie"));
    headers.insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    headers.insert("content-security-policy", csp);
    response
}

/// Pin storage connections to the configured public origin; never reflect a request URL.
pub(crate) fn free_reader_csp(s3: bool) -> Result<axum::http::HeaderValue, StatusCode> {
    let origin = if s3 {
        Some(
            std::env::var("TOR_FREE_S3_PUBLIC_ORIGIN")
                .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?,
        )
    } else {
        None
    };
    free_reader_csp_for_origin(origin.as_deref())
}

pub(crate) fn free_reader_csp_for_origin(
    origin: Option<&str>,
) -> Result<axum::http::HeaderValue, StatusCode> {
    let connect = if let Some(origin) = origin {
        if !super::paid_grants_http::valid_reader_s3_origin(origin) {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
        format!("'self' {origin}")
    } else {
        "'self'".to_owned()
    };
    axum::http::HeaderValue::from_str(&format!("default-src 'none'; script-src 'self'; connect-src {connect}; style-src 'self'; img-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'"))
        .map_err(|_|StatusCode::SERVICE_UNAVAILABLE)
}

#[cfg(test)]
mod guest_excerpt_response_tests {
    use super::*;
    use tor_reading::services::GuestChapterExcerpt;

    #[test]
    fn guest_excerpt_is_private_noindex_and_has_no_storage_connection() {
        let response = guest_excerpt_response(
            &GuestChapterExcerpt {
                book_id: 1,
                chapter_id: 2,
                version_id: 3,
                policy_revision: 4,
                book_title: "Book".into(),
                chapter_title: "Chapter".into(),
                text: String::new(),
            },
            true,
        );
        assert_eq!(response.status(), StatusCode::OK);
        let headers = response.headers();
        assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
        assert_eq!(headers[header::VARY], "Cookie");
        assert_eq!(headers["x-robots-tag"], "noindex, nofollow");
        assert!(headers["content-security-policy"]
            .to_str()
            .unwrap()
            .contains("connect-src 'self';"));
        assert!(!headers.contains_key(header::SET_COOKIE));
        assert!(!headers.contains_key(header::ETAG));
    }
}
