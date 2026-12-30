//! Author-only scheduled free-chapter commands (S058).
use super::*;

#[derive(Deserialize)]
pub(super) struct ReleaseChapterForm {
    pub(super) expected_revision: i64,
    pub(super) version_id: i64,
    pub(super) return_to_delay: Option<String>,
    pub(super) csrf_token: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct ScheduleChapterForm {
    expected_revision: i64,
    version_id: i64,
    scheduled_utc: String,
    csrf_token: Option<String>,
}

pub(super) async fn confirm_release(
    State(state): State<AuthorChapterState>,
    Path((id, chapter_id)): Path<(i64, i64)>,
    headers: HeaderMap,
) -> Response {
    let actor = match session_actor(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    };
    let pending = if let Some(publisher) = state.free_author.as_ref() {
        match publisher.owned(actor, id, chapter_id).await {
            Ok(Some(value)) if !value.published => tor_books::services::authoring::PendingChapter {
                number: value.chapter.number,
                title: value.chapter.title,
                body: value.chapter.body,
                revision: value.chapter.revision,
                version_id: value.version_id,
            },
            Ok(_) => return deny(StatusCode::NOT_FOUND),
            Err(error) => return super::free_editor::error(error),
        }
    } else {
        match state
            .authoring
            .pending_free_chapter(actor, id, chapter_id)
            .await
        {
            Ok(Some(chapter)) => chapter,
            Ok(None) => return deny(StatusCode::NOT_FOUND),
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    };
    let scheduled = match state
        .authoring
        .scheduled_free_chapter(actor, id, chapter_id)
        .await
    {
        Ok(value) => value,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    private_response(
        crate::author_chapter_pages::release_chapter(
            id,
            chapter_id,
            &pending,
            &csrf,
            scheduled.as_ref(),
        ),
        &cookies,
    )
}

pub(super) async fn schedule_chapter(
    State(state): State<AuthorChapterState>,
    Path((id, chapter_id)): Path<(i64, i64)>,
    headers: HeaderMap,
    Form(form): Form<ScheduleChapterForm>,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || !state
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_actor(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    match state
        .authoring
        .schedule_pending_free_chapter(
            actor,
            id,
            chapter_id,
            form.expected_revision,
            form.version_id,
            &form.scheduled_utc,
        )
        .await
    {
        Ok(()) => private_response(
            Redirect::to(&format!("/me/books/{id}/chapters/{chapter_id}/release")),
            &[],
        ),
        Err(AuthorError::Invalid) => deny(StatusCode::BAD_REQUEST),
        Err(AuthorError::Missing) => deny(StatusCode::NOT_FOUND),
        Err(AuthorError::Conflict) => deny(StatusCode::CONFLICT),
        Err(AuthorError::Forbidden) => deny(StatusCode::FORBIDDEN),
        Err(AuthorError::Unavailable) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

pub(super) async fn cancel_schedule(
    State(state): State<AuthorChapterState>,
    Path((id, chapter_id)): Path<(i64, i64)>,
    headers: HeaderMap,
    Form(form): Form<PublishForm>,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || !state
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_actor(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    match state
        .authoring
        .cancel_scheduled_free_chapter(actor, id, chapter_id)
        .await
    {
        Ok(()) => private_response(
            Redirect::to(&format!("/me/books/{id}/chapters/{chapter_id}/release")),
            &[],
        ),
        Err(AuthorError::Invalid) => deny(StatusCode::BAD_REQUEST),
        Err(AuthorError::Missing) => deny(StatusCode::NOT_FOUND),
        Err(AuthorError::Conflict) => deny(StatusCode::CONFLICT),
        Err(AuthorError::Forbidden) => deny(StatusCode::FORBIDDEN),
        Err(AuthorError::Unavailable) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

/// Reuse the exact owner release endpoint and its live CSRF/session checks.
/// A stale form cannot change a different chapter or a newer saved edition.
pub(super) async fn redelay(
    state: &AuthorChapterState,
    actor: i64,
    book: i64,
    chapter: i64,
    token: &str,
    form: &ReleaseChapterForm,
) -> Response {
    if form.return_to_delay.as_deref() != Some("1") {
        return deny(StatusCode::BAD_REQUEST);
    }
    match state
        .authoring
        .redelay_published_chapter(
            actor,
            &session_token_digest(token),
            book,
            chapter,
            form.expected_revision,
            form.version_id,
        )
        .await
    {
        Ok(()) => private_response(
            Redirect::to(&format!("/me/books/{book}/chapters/{chapter}/edit")),
            &[],
        ),
        Err(error) => super::free_editor::error(error),
    }
}
