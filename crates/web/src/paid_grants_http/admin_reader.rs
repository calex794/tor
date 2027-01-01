//! S065/C-12: administrator access to the common protected reader surface.
//! No keys, private body or selected historical edition are exposed in HTML.
use super::*;
use axum::response::IntoResponse;
use tor_commerce::repositories::admin_reader_entitlements::{AdminReaderChapter, AdminReaderView};

#[derive(Clone)]
pub(crate) struct AdminReaderOrigin(pub(crate) String);

// The old URL remains a guarded compatibility alias, not a separate design.
pub(super) async fn admin_reader(
    State(state): State<AdminReaderState>,
    Path(raw_chapter): Path<String>,
    headers: HeaderMap,
) -> Response {
    let s3_origin = state.reader_s3_origin.as_deref();
    let Some(session) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&session);
    let actor = match state.accounts.session_actor(&digest).await {
        Ok(Some(actor)) if actor.administrator => actor,
        Ok(Some(_)) => return deny(StatusCode::FORBIDDEN),
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let Some(chapter_id) = positive(&raw_chapter) else {
        return deny(StatusCode::NOT_FOUND);
    };
    let Ok(actor_id) = PositiveId::new(actor.actor.user_id.get()) else {
        return deny(StatusCode::SERVICE_UNAVAILABLE);
    };
    let authority = PgAdministratorReaderEntitlements::new(state.accounts.pool().clone(), digest);
    match authorized_view(
        &authority,
        Actor { user_id: actor_id },
        chapter_id,
        &state.cookies,
        &headers,
        s3_origin,
    )
    .await
    {
        Ok(Some(response)) => response,
        Ok(None) if s3_origin.is_none() => deny(StatusCode::NOT_FOUND),
        Ok(None) => deny(StatusCode::FORBIDDEN),
        Err(error) => deny(error),
    }
}

pub(crate) async fn authorized_view(
    authority: &PgAdministratorReaderEntitlements,
    actor: Actor,
    chapter_id: PositiveId,
    cookies: &CookiePolicy,
    headers: &HeaderMap,
    s3_origin: Option<&str>,
) -> Result<Option<Response>, StatusCode> {
    // Preserve the current working draft precedence and existing entitlement.
    let (pinned, unsealed) = match authority
        .unsealed_version(actor, chapter_id)
        .await
        .map_err(status)?
    {
        Some(pinned) => (pinned, true),
        None if s3_origin.is_some() => match authority
            .resolve_entitlement(actor, chapter_id, None)
            .await
            .map_err(status)?
        {
            EntitlementDecision::Allowed { pinned } if pinned.chapter_id == chapter_id => {
                (pinned, false)
            }
            EntitlementDecision::Allowed { .. } => return Err(StatusCode::CONFLICT),
            EntitlementDecision::Denied { .. } => return Ok(None),
        },
        None => return Ok(None),
    };
    let Some(view) = authority
        .current_reader_view(actor, pinned, s3_origin.is_some())
        .await
        .map_err(status)?
    else {
        return Err(StatusCode::CONFLICT);
    };
    let (csrf, cookies) = cookies.csrf_for_page(headers);
    let s3_origin = s3_origin.unwrap_or("");
    let free_origin = if cfg!(feature = "s3-free") {
        std::env::var("TOR_FREE_S3_PUBLIC_ORIGIN").unwrap_or_default()
    } else {
        String::new()
    };
    if !free_origin.is_empty() && !valid_reader_s3_origin(&free_origin) {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    let html = reader_view(&view, chapter_id, unsealed, &csrf, s3_origin, &free_origin);
    let mut response = private_response(html, &cookies);
    let optional_s3 = if s3_origin.is_empty() {
        String::new()
    } else {
        format!(" {s3_origin}")
    };
    let optional_free = if free_origin.is_empty() {
        String::new()
    } else {
        format!(" {free_origin}")
    };
    let csp = format!(
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; \
         connect-src 'self'{optional_s3}{optional_free}; form-action 'self'; base-uri 'none'; frame-ancestors 'none'"
    );
    let Ok(value) = HeaderValue::from_str(&csp) else {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    };
    response
        .headers_mut()
        .insert("content-security-policy", value);
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
        .headers_mut()
        .insert("x-robots-tag", HeaderValue::from_static("noindex"));

    Ok(Some(response))
}

fn reader_view(
    view: &AdminReaderView,
    chapter_id: PositiveId,
    unsealed: bool,
    csrf: &str,
    s3_origin: &str,
    free_origin: &str,
) -> axum::response::Html<String> {
    use crate::pages::{escape_html, reader_shell};
    let id = chapter_id.get();
    let attributes = format!(
        r#"data-admin-chapter-reader data-chapter-id="{id}" data-admin-unsealed="{unsealed}" data-chapter-number="{}" data-csrf-token="{}" data-s3-origin="{}" data-free-s3-origin="{}""#,
        view.chapter_number,
        escape_html(csrf),
        escape_html(s3_origin),
        escape_html(free_origin),
    );
    let back = format!(
        r#"<a class="reader-topbar__back" href="/books/{}" aria-label="К книге"><span aria-hidden="true">←</span><span class="reader-topbar__back-label">К книге</span></a>"#,
        view.book_id
    );
    let mut rows = String::new();
    for chapter in &view.chapters {
        use std::fmt::Write;
        let title = escape_html(&chapter.title);
        let destination = if chapter.id == id {
            format!(r#"<span aria-current="page">{title}</span>"#)
        } else {
            format!(r#"<a href="/reader/{}">{title}</a>"#, chapter.id)
        };
        let current = if chapter.id == id {
            " reader-paid__toc-row--current"
        } else {
            ""
        };
        write!(
            rows,
            r#"<li class="reader-paid__toc-row{current}" data-toc-id="{}" data-toc-no="{}">{destination}</li>"#,
            chapter.id, chapter.number
        )
        .expect("write authorized metadata");
    }
    let toc = reader_shell::protected_toc(
        &rows,
        "Текущая и соседние главы",
        &format!(
            r#"<p class="reader-paid__toc-more"><a href="/books/{}#chapters">Полное оглавление книги</a></p>"#,
            view.book_id
        ),
    );
    let nav_link = |chapter: Option<&AdminReaderChapter>, previous: bool| {
        let Some(chapter) = chapter else {
            return String::new();
        };
        let (rel, label) = if previous {
            ("prev", "Предыдущая")
        } else {
            ("next", "Следующая")
        };
        format!(
            r#"<a rel="{rel}" href="/reader/{}" aria-label="{label} глава" title="{}">{label}</a>"#,
            chapter.id,
            escape_html(&chapter.title)
        )
    };
    let index = view.chapters.iter().position(|chapter| chapter.id == id);
    let prev = nav_link(
        index
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| view.chapters.get(i)),
        true,
    );
    let next = nav_link(index.and_then(|i| view.chapters.get(i + 1)), false);
    let (top, bottom) = reader_shell::navigation(&prev, &next, false);
    reader_shell::protected_reader(reader_shell::ProtectedReaderView {
        attributes: &attributes,
        back: &back,
        book_id: view.book_id,
        book_title: &view.book_title,
        chapter_title: &view.chapter_title,
        toc: &toc,
        header_extra: r#"<p class="reader-page__meta">Административный просмотр</p>"#,
        status_attribute: "data-admin-status",
        before_text: "",
        top_nav: &top,
        article_attributes: r#"data-admin-content aria-label="Текст главы""#,
        after_text: "",
        bottom_nav: &bottom,
        script: "/assets/odmen-reader.mjs",
    })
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
                let mut js = String::from(include_str!("../../assets/newboo-admin-reader.mjs"));
                crate::pages::reader_toc_assets::append(
                    &mut js,
                    include_str!("../../assets/newboo-admin-toc.js"),
                );
                crate::pages::reader_shell::versioned_script(&js)
            });
            JS.as_str()
        },
    )
}
