//! C/H: account-only free reading and the explicit continuation prompt.
use super::{deny, session_user, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, Method, StatusCode},
    response::{Redirect, Response},
};
use tor_discussions::repositories::public_chapter_comments::PgPublicChapterComments;
use tor_reading::domain::renderer::valid_reader_length;
use tor_reading::repositories::free_open_capture::PgFreeOpenCapture;
use tor_reading::services::progress::SavedPlaceState;

#[derive(serde::Deserialize)]
pub(super) struct IssueFeedbackQuery {
    issue: Option<String>,
}

/// Private verified reader; public free chapters use /reader/{id}.
pub(super) async fn page(
    State(state): State<AuthState>,
    Path(id): Path<u64>,
    Query(query): Query<IssueFeedbackQuery>,
    headers: HeaderMap,
    method: Method,
    observation: crate::editorial_http::display::Issuer,
) -> Response {
    if crate::public_reader_http::is_speculative_navigation(&headers) {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => {
            let destination = format!("/login?next=/read/{id}");
            return private_response(Redirect::to(&destination), &[]);
        }
        Err(status) => return deny(status),
    };
    // Recheck the same session inside the PostgreSQL query returning chapter text.
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = tor_accounts::services::security::session_token_digest(&token);
    let public = state
        .reader
        .public_chapter_with_transport_for_session(id, Some(&digest))
        .await;
    let (resolved, pending_read) = match public {
        Ok(None) => (
            state
                .reader
                .pending_chapter_with_transport_for_session(id, Some(&digest))
                .await,
            true,
        ),
        other => (other, false),
    };
    let (chapter, requires_same_origin) = match resolved {
        Ok(Some((chapter, restricted))) if valid_reader_length(&chapter.body_markdown) => {
            (chapter, restricted)
        }
        Ok(Some(_)) => return deny(StatusCode::PAYLOAD_TOO_LARGE),
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let (Ok(chapter_id), Ok(version_id)) = (i64::try_from(id), i64::try_from(chapter.version_id))
    else {
        return deny(StatusCode::NOT_FOUND);
    };
    // The form revision and the pending anchor come from the same
    // actor/session-scoped cursor. It cannot grant access to another edition.
    let cursor = match state
        .sync
        .free_state_for_session(actor, chapter_id, Some(&digest))
        .await
    {
        Ok(cursor) => cursor,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let revision = cursor.as_ref().map_or(0, |p| p.receipt.revision);
    let saved = if pending_read {
        match cursor.as_ref() {
            Some(p) if p.chapter_id == chapter_id && p.version_id == version_id => {
                SavedPlaceState::Current(p.place)
            }
            Some(p) if p.chapter_id == chapter_id => SavedPlaceState::PreviousVersion,
            _ => SavedPlaceState::NotSaved,
        }
    } else {
        match state
            .progress
            .saved_state(actor, chapter_id, version_id)
            .await
        {
            Ok(saved) => saved,
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    };
    let completed = match state.sync.completion_event_id(actor, chapter_id).await {
        Ok(event) => event.is_some(),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let demand = if !pending_read && completed && chapter.next_chapter_id.is_none() {
        let Ok(book_id) = i64::try_from(chapter.book_id) else {
            return deny(StatusCode::NOT_FOUND);
        };
        match state.demand.state(actor, book_id, chapter_id).await {
            Ok(status) => Some(status),
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    } else {
        None
    };
    // Statistics are best-effort; their failure must never deny reading.
    if method == Method::GET
        && let Err(error) =
            tor_reading::repositories::book_stats::PgBookStats::new(state.accounts.pool().clone())
                .record_open(chapter_id, Some(actor))
                .await
    {
        tracing::warn!(?error, "book statistics open not recorded");
    }
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    // The discussion is optional, never a fallback to an unrelated edition.
    // Recheck the session and the exact free version like /reader/{id}.
    let comments = if pending_read {
        None
    } else {
        match PgPublicChapterComments::new(state.accounts.pool().clone())
            .list_free_for_session(chapter_id, version_id, None, 25, Some(&digest))
            .await
        {
            Ok(comments) => comments,
            Err(_) => {
                tracing::warn!("chapter discussion unavailable");
                None
            }
        }
    };
    let options = pages::PrivateReaderOptions {
        comments: comments.as_ref(),
        demand,
        issue: query.issue.as_deref(),
    };
    let html = if requires_same_origin {
        pages::private_reader_with_transport(
            id,
            (&chapter, true),
            &csrf,
            saved,
            revision,
            completed,
            options,
        )
    } else {
        pages::private_reader_with_options(id, &chapter, &csrf, saved, revision, completed, options)
    };
    let html = if pending_read {
        // Recheck after the cursor and completion reads. Neither a stale
        // session nor a changed publication may expose the rendered text.
        match state
            .reader
            .pending_chapter_with_transport_for_session(id, Some(&digest))
            .await
        {
            Ok(Some((current, true))) if current == chapter => html,
            Ok(_) => return deny(StatusCode::NOT_FOUND),
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    } else {
        let html = crate::author_chapter_http::reader_link::decorate(
            tor_books::repositories::postgres::PgAuthoring::new(state.accounts.pool().clone()),
            actor,
            (chapter.book_id as i64, chapter_id),
            html,
        )
        .await;
        state
            .editorial
            .attach(
                &headers,
                tor_contracts::exposure::PromotionSlot::ChapterEndFree,
                i64::try_from(chapter.book_id).ok(),
                html,
                crate::editorial_http::display::issuer(&observation),
            )
            .await
    };
    let mut response = private_response(html, &cookies);
    // E-12: the only new script is self-hosted and cannot run inline JS.
    let csp = match crate::public_reader_http::free_reader_csp(
        cfg!(feature = "s3-free") && chapter.body_markdown.is_empty() && !requires_same_origin,
    ) {
        Ok(value) => value,
        Err(error) => return deny(error),
    };
    response
        .headers_mut()
        .insert("content-security-policy", csp);
    // C-08: the authenticated private reader also opens the exact displayed
    // FREE edition. A bodyless S3 shell is NOT a verified open and must wait
    // for the browser SHA-checked confirmation endpoint.
    if method == Method::GET && !chapter.body_markdown.is_empty() {
        match PgFreeOpenCapture::new(state.accounts.pool().clone())
            .record_for_session(actor, chapter_id, version_id, Some(&digest))
            .await
        {
            Ok(true) if !pending_read && !chapter.body_markdown.trim().is_empty() => {
                response
                    .extensions_mut()
                    .insert(crate::flow_exposure::ReadingPage {
                        edition: version_id,
                        binding: digest,
                    });
            }
            Err(_) if pending_read => return deny(StatusCode::SERVICE_UNAVAILABLE),
            Ok(false) if pending_read => return deny(StatusCode::NOT_FOUND),
            Err(error) => tracing::warn!(?error, "private exact FREE open not recorded"),
            Ok(_) => {}
        }
    }
    if pending_read {
        response.headers_mut().insert(
            "x-robots-tag",
            axum::http::HeaderValue::from_static("noindex, nofollow"),
        );
        response
    } else {
        crate::recommendation_http::visits::book_response(response, chapter.book_id, 1)
    }
}
